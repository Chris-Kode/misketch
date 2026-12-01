//! Gaussian blur on pixel planes: three box blurs (indistinguishable from a
//! true Gaussian), computed on a downsampled copy for large radii so the cost
//! stays bounded whatever the radius.

/// Blurs interleaved 8-bit channels in place with a Gaussian of standard
/// deviation `sigma` pixels. `channels` is 1 for alpha planes and 4 for
/// premultiplied RGBA. Pixels outside the plane count as transparent.
pub(crate) fn gaussian_blur(
    data: &mut [u8],
    width: usize,
    height: usize,
    channels: usize,
    sigma: f64,
) {
    if sigma.is_nan() || sigma <= 0.2 || width == 0 || height == 0 {
        return;
    }
    // Box passes on a plane reduced by `factor` cost the same for any
    // sigma; the reduction itself acts as part of the blur.
    let factor = if sigma > 6.0 {
        1usize << ((sigma / 3.0).log2().floor() as u32).min(6)
    } else {
        1
    };
    if factor == 1 {
        blur_in_place(data, width, height, channels, sigma);
        return;
    }
    let (small_width, small_height) = (width.div_ceil(factor), height.div_ceil(factor));
    let mut small = downsample(data, width, height, channels, factor);
    let residual = (sigma * sigma - (factor * factor) as f64 / 12.0)
        .max(0.25)
        .sqrt()
        / factor as f64;
    blur_in_place(&mut small, small_width, small_height, channels, residual);
    upsample(
        &small,
        small_width,
        small_height,
        data,
        width,
        height,
        channels,
        factor,
    );
}

fn blur_in_place(data: &mut [u8], width: usize, height: usize, channels: usize, sigma: f64) {
    let mut scratch = vec![0u8; data.len()];
    for radius in box_radii(sigma) {
        if radius == 0 {
            continue;
        }
        box_horizontal(data, &mut scratch, width, height, channels, radius);
        box_vertical(&scratch, data, width, height, channels, radius);
    }
}

/// Radii of three box blurs whose sequence approximates a Gaussian.
fn box_radii(sigma: f64) -> [usize; 3] {
    let passes = 3.0;
    let ideal = (12.0 * sigma * sigma / passes + 1.0).sqrt();
    let mut lower = ideal.floor() as i64;
    if lower % 2 == 0 {
        lower -= 1;
    }
    let lower = lower.max(1);
    let upper = lower + 2;
    let lower_f = lower as f64;
    let count_lower = ((12.0 * sigma * sigma
        - passes * lower_f * lower_f
        - 4.0 * passes * lower_f
        - 3.0 * passes)
        / (-4.0 * lower_f - 4.0))
        .round() as i64;
    [0, 1, 2].map(|pass| {
        let size = if pass < count_lower { lower } else { upper };
        ((size - 1) / 2) as usize
    })
}

fn box_horizontal(
    source: &[u8],
    target: &mut [u8],
    width: usize,
    height: usize,
    channels: usize,
    radius: usize,
) {
    let window = (2 * radius + 1) as u32;
    let half = window / 2;
    for y in 0..height {
        let row = y * width * channels;
        for channel in 0..channels {
            let at = |x: usize| u32::from(source[row + x * channels + channel]);
            let mut sum: u32 = (0..=radius.min(width - 1)).map(at).sum();
            for x in 0..width {
                target[row + x * channels + channel] = ((sum + half) / window) as u8;
                if x + radius + 1 < width {
                    sum += at(x + radius + 1);
                }
                if x >= radius {
                    sum -= at(x - radius);
                }
            }
        }
    }
}

fn box_vertical(
    source: &[u8],
    target: &mut [u8],
    width: usize,
    height: usize,
    channels: usize,
    radius: usize,
) {
    let window = (2 * radius + 1) as u32;
    let half = window / 2;
    let stride = width * channels;
    let mut sums = vec![0u32; stride];
    for y in 0..=radius.min(height - 1) {
        for (sum, value) in sums.iter_mut().zip(&source[y * stride..(y + 1) * stride]) {
            *sum += u32::from(*value);
        }
    }
    for y in 0..height {
        let out = &mut target[y * stride..(y + 1) * stride];
        for (value, sum) in out.iter_mut().zip(&sums) {
            *value = ((sum + half) / window) as u8;
        }
        if y + radius + 1 < height {
            let add = &source[(y + radius + 1) * stride..(y + radius + 2) * stride];
            for (sum, value) in sums.iter_mut().zip(add) {
                *sum += u32::from(*value);
            }
        }
        if y >= radius {
            let remove = &source[(y - radius) * stride..(y - radius + 1) * stride];
            for (sum, value) in sums.iter_mut().zip(remove) {
                *sum -= u32::from(*value);
            }
        }
    }
}

fn downsample(data: &[u8], width: usize, height: usize, channels: usize, factor: usize) -> Vec<u8> {
    let (small_width, small_height) = (width.div_ceil(factor), height.div_ceil(factor));
    let mut sums = vec![0u32; small_width * small_height * channels];
    for y in 0..height {
        let small_row = (y / factor) * small_width;
        for x in 0..width {
            let small = (small_row + x / factor) * channels;
            let source = (y * width + x) * channels;
            for channel in 0..channels {
                sums[small + channel] += u32::from(data[source + channel]);
            }
        }
    }
    // Edge blocks are partial; dividing by the full block size treats the
    // missing pixels as transparent, matching the blur's edge rule.
    let area = (factor * factor) as u32;
    sums.into_iter()
        .map(|sum| ((sum + area / 2) / area) as u8)
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn upsample(
    small: &[u8],
    small_width: usize,
    small_height: usize,
    target: &mut [u8],
    width: usize,
    height: usize,
    channels: usize,
    factor: usize,
) {
    // Bilinear interpolation in 8-bit fixed point: weights in 0..=256.
    let scale = 1.0 / factor as f64;
    let sample_axis = |position: usize, size: usize| {
        let center = (position as f64 + 0.5) * scale - 0.5;
        let floor = center.floor();
        let weight = ((center - floor) * 256.0).round() as u32;
        let low = (floor as i64).clamp(0, size as i64 - 1) as usize;
        let high = (floor as i64 + 1).clamp(0, size as i64 - 1) as usize;
        (low, high, weight)
    };
    let columns: Vec<_> = (0..width)
        .map(|x| {
            let (left, right, weight) = sample_axis(x, small_width);
            (left * channels, right * channels, weight)
        })
        .collect();
    for y in 0..height {
        let (top, bottom, fy) = sample_axis(y, small_height);
        let upper_row = &small[top * small_width * channels..(top + 1) * small_width * channels];
        let lower_row =
            &small[bottom * small_width * channels..(bottom + 1) * small_width * channels];
        let out = &mut target[y * width * channels..(y + 1) * width * channels];
        for (x, &(left, right, fx)) in columns.iter().enumerate() {
            for channel in 0..channels {
                let horizontal = |row: &[u8]| {
                    u32::from(row[left + channel]) * (256 - fx)
                        + u32::from(row[right + channel]) * fx
                };
                let value = horizontal(upper_row) * (256 - fy) + horizontal(lower_row) * fy;
                out[x * channels + channel] = ((value + 32_768) >> 16) as u8;
            }
        }
    }
}
