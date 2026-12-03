//! Per-pixel effects on premultiplied RGBA buffers: grain (noise), roughened
//! edges (texture), blurs whose radius varies across the layer
//! (progressive), and glass.
//!
//! Every random pattern is a pure function of the layer's local coordinates,
//! so it is identical in every tile, at every pan position, and in exports.

use kurbo::{Affine, Point, Size, Vec2};
use misketch_core::{Blur, Color, Glass, Noise, NoiseMode, Texture};
use tiny_skia::Pixmap;

use crate::effects::gaussian_blur;

/// Sprinkles grain over `pixmap` where `coverage` (one byte per pixel) is
/// painted. `to_local` maps pixel coordinates to the layer's local ones,
/// where grains are laid out on a grid of the noise's size.
pub(crate) fn add_noise(pixmap: &mut Pixmap, coverage: &[u8], noise: &Noise, to_local: Affine) {
    let width = pixmap.width() as usize;
    // Grains smaller than a pixel would shimmer: they become pixel sized.
    let pixel = 1.0 / linear_scale(to_local.inverse()).max(1e-9);
    let size = noise.size.max(pixel).max(1e-3);
    let density = noise.density.clamp(0.0, 1.0);
    let data = pixmap.data_mut();
    for (index, cover) in coverage.iter().enumerate() {
        if *cover == 0 {
            continue;
        }
        let center = Point::new((index % width) as f64 + 0.5, (index / width) as f64 + 0.5);
        let local = to_local * center;
        let cell = (
            (local.x / size).floor() as i64,
            (local.y / size).floor() as i64,
        );
        let roll = hash(cell.0, cell.1, 0);
        if unit(roll) >= density {
            continue;
        }
        let color = match noise.mode {
            NoiseMode::Mono => noise.color,
            NoiseMode::Duo if hash(cell.0, cell.1, 1) & 1 == 0 => noise.color,
            NoiseMode::Duo => noise.second_color,
            NoiseMode::Multi => {
                let hue = unit(hash(cell.0, cell.1, 2)) * 6.0;
                let [r, g, b] = hue_rgb(hue);
                Color::rgba(
                    r,
                    g,
                    b,
                    (noise.opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
                )
            }
        };
        let alpha = mul(color.a, *cover);
        let at = index * 4;
        let keep = 255 - alpha;
        for (channel, value) in [color.r, color.g, color.b].into_iter().enumerate() {
            data[at + channel] = mul(value, alpha).saturating_add(mul(data[at + channel], keep));
        }
        data[at + 3] = alpha.saturating_add(mul(data[at + 3], keep));
    }
}

/// `pixmap` displaced by a smooth random field, which roughens its edges.
/// `to_local` maps pixel coordinates to the layer's local ones, where the
/// field has features of the texture's size and moves things by up to its
/// radius. With `clip_to_shape`, the result stays inside the original.
pub(crate) fn roughen(pixmap: &Pixmap, texture: &Texture, to_local: Affine) -> Pixmap {
    let (width, height) = (pixmap.width() as usize, pixmap.height() as usize);
    let mut out = pixmap.clone();
    let radius = texture.radius.max(0.0);
    let size = texture.size.max(0.5);
    if radius == 0.0 {
        return out;
    }
    let from_local = to_local.inverse();
    let [a, b, c, d, ..] = from_local.as_coeffs();
    // The fields' random values, looked up instead of hashed per pixel.
    let corners = [
        (0.0, 0.0),
        (width as f64, 0.0),
        (0.0, height as f64),
        (width as f64, height as f64),
    ]
    .map(|(x, y)| to_local * Point::new(x, y));
    let area = corners.iter().fold(
        kurbo::Rect::from_points(corners[0], corners[0]),
        |area, corner| area.union_pt(*corner),
    );
    let area = kurbo::Rect::new(
        area.x0 / size,
        area.y0 / size,
        area.x1 / size,
        area.y1 / size,
    );
    let horizontal = Field::new(11, area);
    let vertical = Field::new(23, area);
    let source = pixmap.data();
    let target = out.data_mut();
    for y in 0..height {
        for x in 0..width {
            let center = Point::new(x as f64 + 0.5, y as f64 + 0.5);
            let local = to_local * center;
            let (u, v) = (local.x / size, local.y / size);
            let field = Vec2::new(
                horizontal.at(u, v) * 2.0 - 1.0,
                vertical.at(u, v) * 2.0 - 1.0,
            ) * radius;
            let shift = Vec2::new(a * field.x + c * field.y, b * field.x + d * field.y);
            let sample = bilinear(
                source,
                width,
                height,
                center.x + shift.x - 0.5,
                center.y + shift.y - 0.5,
            );
            let at = (y * width + x) * 4;
            if texture.clip_to_shape {
                let limit = source[at + 3];
                for (channel, value) in sample.into_iter().enumerate() {
                    target[at + channel] = mul(value, limit);
                }
            } else {
                target[at..at + 4].copy_from_slice(&sample);
            }
        }
    }
    out
}

/// Blurs interleaved channels with a Gaussian whose standard deviation
/// varies per pixel: `sigma_at(x, y)` gives it (in pixels) at a pixel
/// center, at most `largest`. A few uniform blurs (fixed by `largest`, so
/// every tile of a layer uses the same ones) are made and each pixel
/// interpolates between the two that bracket its deviation.
pub(crate) fn progressive_blur(
    data: &mut [u8],
    width: usize,
    height: usize,
    channels: usize,
    largest: f64,
    sigma_at: impl Fn(f64, f64) -> f64,
) {
    if largest <= 0.2 || width == 0 || height == 0 {
        return;
    }
    let sigmas: Vec<f32> = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| sigma_at(x as f64 + 0.5, y as f64 + 0.5).clamp(0.0, largest) as f32)
        .collect();
    // Levels double in deviation: blurs between them differ little enough
    // that interpolating is invisible.
    // The largest is always a level, however small, so every deviation
    // has a level at or above it.
    let mut levels = vec![0.0f32, largest as f32];
    let mut level = largest as f32 / 2.0;
    while level > 0.75 {
        levels.push(level);
        level /= 2.0;
    }
    levels.sort_by(f32::total_cmp);
    // Each level is blurred only over the pixels that use it (those between
    // its neighbors), plus the blur's reach.
    let bands: Vec<Option<Band>> = (0..levels.len())
        .map(|index| {
            if index == 0 {
                return None;
            }
            let below = levels[index - 1];
            let above = levels.get(index + 1).copied().unwrap_or(f32::INFINITY);
            let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
            for (pixel, sigma) in sigmas.iter().enumerate() {
                if *sigma > below && *sigma <= above {
                    let (x, y) = (pixel % width, pixel / width);
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
            if x0 > x1 {
                return None;
            }
            let reach = (levels[index] * 3.0).ceil() as usize + 8;
            Some(Band::blurred(
                data,
                width,
                height,
                channels,
                f64::from(levels[index]),
                [
                    x0.saturating_sub(reach),
                    y0.saturating_sub(reach),
                    (x1 + reach + 1).min(width),
                    (y1 + reach + 1).min(height),
                ],
            ))
        })
        .collect();
    let original = data.to_vec();
    for (pixel, sigma) in sigmas.iter().enumerate() {
        if *sigma <= 0.0 {
            continue;
        }
        let upper = levels
            .iter()
            .position(|level| level >= sigma)
            .unwrap_or(levels.len() - 1)
            .max(1);
        let (low, high) = (levels[upper - 1], levels[upper]);
        let mix = if high > low {
            ((sigma - low) / (high - low)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let weight = (mix * 256.0).round() as u32;
        let (x, y) = (pixel % width, pixel / width);
        let level_at = |index: usize, channel: usize| -> u32 {
            match &bands[index] {
                Some(band) => u32::from(band.at(x, y, channel)),
                None => u32::from(original[pixel * channels + channel]),
            }
        };
        for channel in 0..channels {
            let value =
                level_at(upper - 1, channel) * (256 - weight) + level_at(upper, channel) * weight;
            data[pixel * channels + channel] = ((value + 128) >> 8) as u8;
        }
    }
}

/// A rectangle of a buffer, blurred.
struct Band {
    pixels: Vec<u8>,
    x0: usize,
    y0: usize,
    width: usize,
    channels: usize,
}

impl Band {
    /// The part `[x0, y0, x1, y1)` of `data` blurred with deviation `sigma`.
    fn blurred(
        data: &[u8],
        width: usize,
        _height: usize,
        channels: usize,
        sigma: f64,
        [x0, y0, x1, y1]: [usize; 4],
    ) -> Self {
        let band_width = x1 - x0;
        let mut pixels = Vec::with_capacity(band_width * (y1 - y0) * channels);
        for y in y0..y1 {
            pixels
                .extend_from_slice(&data[(y * width + x0) * channels..(y * width + x1) * channels]);
        }
        gaussian_blur(&mut pixels, band_width, y1 - y0, channels, sigma);
        Self {
            pixels,
            x0,
            y0,
            width: band_width,
            channels,
        }
    }

    /// One channel of the blurred pixel at `(x, y)` of the whole buffer.
    fn at(&self, x: usize, y: usize, channel: usize) -> u8 {
        self.pixels[((y - self.y0) * self.width + (x - self.x0)) * self.channels + channel]
    }
}

/// The radius of `blur` at `point` (the layer's local coordinates) on a
/// layer of `size`: its start radius before the ramp's start, its radius
/// past the ramp's end, and linear in between. Uniform blurs have their
/// radius everywhere.
pub(crate) fn ramp_radius(blur: &Blur, size: Size, point: Point) -> f64 {
    let Some(ramp) = &blur.progressive else {
        return blur.radius;
    };
    let start = Point::new(ramp.start[0] * size.width, ramp.start[1] * size.height);
    let end = Point::new(ramp.end[0] * size.width, ramp.end[1] * size.height);
    let axis = end - start;
    let length = axis.hypot2();
    let t = if length > 1e-12 {
        ((point - start).dot(axis) / length).clamp(0.0, 1.0)
    } else {
        1.0
    };
    ramp.start_radius + (blur.radius - ramp.start_radius) * t
}

/// What glass shows: `backdrop` (premultiplied RGBA, `width × height`)
/// frosted, refracted near the edges of the shape given by `coverage` (one
/// byte per pixel, same size), split into colors and lit. `scale` is device
/// pixels per layer pixel; `light` is the direction light comes from, in
/// pixel space. Returns the glass pixels for the whole buffer; callers keep
/// them only inside the shape. Around the shape the glass carries on as its
/// edge would, so a result scaled up stays true right up to the edge.
pub(crate) fn glass(
    backdrop: &[u8],
    coverage: &[u8],
    width: usize,
    height: usize,
    glass: &Glass,
    scale: f64,
    light: Vec2,
) -> Vec<u8> {
    let mut frosted = backdrop.to_vec();
    gaussian_blur(
        &mut frosted,
        width,
        height,
        4,
        glass.frost.max(0.0) / 2.0 * scale,
    );
    // A height field: 1 deep inside the shape, falling to 0 across the
    // rounded edge.
    let depth = (glass.depth * scale).max(0.5);
    // In floating point: the slope of an 8-bit field would be too coarse
    // and speckle the refraction.
    let mut height_field: Vec<f32> = coverage
        .iter()
        .map(|cover| f32::from(*cover) / 255.0)
        .collect();
    blur_plane(&mut height_field, width, height, depth / 2.0);
    let level =
        |x: usize, y: usize| f64::from(height_field[y.min(height - 1) * width + x.min(width - 1)]);
    let bend = glass.refraction.clamp(0.0, 1.0) * depth * 2.0;
    let spread = glass.dispersion.clamp(0.0, 1.0) * 0.35;
    let intensity = glass.light_intensity.clamp(0.0, 1.0);
    let mut out = vec![0u8; backdrop.len()];
    for y in 0..height {
        for x in 0..width {
            let at = y * width + x;
            // Slope of the edge, pointing into the glass.
            let slope = Vec2::new(
                level(x + 1, y) - level(x.saturating_sub(1), y),
                level(x, y + 1) - level(x, y.saturating_sub(1)),
            ) * 0.5;
            // Away from the edges the glass is flat: no refraction, no light.
            if slope.hypot() * depth < 1e-3 {
                let at = at * 4;
                out[at..at + 4].copy_from_slice(&frosted[at..at + 4]);
                continue;
            }
            // Edges magnify what is behind them: sample toward the inside.
            // The slope peaks near 1.6 / depth, so edges shift by up to
            // about refraction × depth.
            let shift = slope * depth * bend * 0.3;
            let (px, py) = (x as f64, y as f64);
            let red = bilinear(
                &frosted,
                width,
                height,
                px + shift.x * (1.0 + spread),
                py + shift.y * (1.0 + spread),
            );
            let green = bilinear(&frosted, width, height, px + shift.x, py + shift.y);
            let blue = bilinear(
                &frosted,
                width,
                height,
                px + shift.x * (1.0 - spread),
                py + shift.y * (1.0 - spread),
            );
            let mut color = [red[0], green[1], blue[2], green[3]];
            // Light catches edges facing it and leaves the others darker.
            let steepness = (slope.hypot() * depth).min(1.0);
            let facing = if slope.hypot() > 1e-9 {
                -slope.normalize().dot(light)
            } else {
                0.0
            };
            let highlight = intensity * steepness * facing.max(0.0);
            let shade = intensity * 0.35 * steepness * (-facing).max(0.0);
            let alpha = f64::from(color[3]);
            for value in &mut color[..3] {
                let lit = f64::from(*value) * (1.0 - shade) + alpha * highlight;
                *value = lit.round().clamp(0.0, 255.0) as u8;
            }
            let at = at * 4;
            out[at..at + 4].copy_from_slice(&color);
        }
    }
    out
}

/// Blurs a plane of floats with three box passes approximating a Gaussian
/// of deviation `sigma` pixels; values outside count as zero.
fn blur_plane(plane: &mut [f32], width: usize, height: usize, sigma: f64) {
    if sigma <= 0.2 || width == 0 || height == 0 {
        return;
    }
    // Box width for three passes: sqrt(12σ²/3 + 1).
    let radius = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0)
        .round()
        .max(1.0) as usize;
    let window = (2 * radius + 1) as f32;
    let mut line = Vec::new();
    for _ in 0..3 {
        for y in 0..height {
            line.clear();
            line.extend_from_slice(&plane[y * width..(y + 1) * width]);
            box_line(
                &line,
                |x, value| plane[y * width + x] = value,
                width,
                radius,
                window,
            );
        }
        for x in 0..width {
            line.clear();
            line.extend((0..height).map(|y| plane[y * width + x]));
            box_line(
                &line,
                |y, value| plane[y * width + x] = value,
                height,
                radius,
                window,
            );
        }
    }
}

/// One box pass over `line`, writing each averaged value through `write`.
fn box_line(
    line: &[f32],
    mut write: impl FnMut(usize, f32),
    length: usize,
    radius: usize,
    window: f32,
) {
    let mut sum: f32 = line[..=radius.min(length - 1)].iter().sum();
    for index in 0..length {
        write(index, sum / window);
        if index + radius + 1 < length {
            sum += line[index + radius + 1];
        }
        if index >= radius {
            sum -= line[index - radius];
        }
    }
}

/// How much `transform` scales lengths, on average over directions.
fn linear_scale(transform: Affine) -> f64 {
    transform.determinant().abs().sqrt()
}

/// Bilinear sample of premultiplied RGBA at pixel coordinates (pixel
/// centers at integers), transparent outside.
fn bilinear(data: &[u8], width: usize, height: usize, x: f64, y: f64) -> [u8; 4] {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let pixel = |px: i64, py: i64| -> [f64; 4] {
        if px < 0 || py < 0 || px >= width as i64 || py >= height as i64 {
            return [0.0; 4];
        }
        let at = (py as usize * width + px as usize) * 4;
        [0, 1, 2, 3].map(|channel| f64::from(data[at + channel]))
    };
    let (x0, y0) = (x0 as i64, y0 as i64);
    let [a, b, c, d] = [
        pixel(x0, y0),
        pixel(x0 + 1, y0),
        pixel(x0, y0 + 1),
        pixel(x0 + 1, y0 + 1),
    ];
    [0, 1, 2, 3].map(|channel| {
        let top = a[channel] * (1.0 - fx) + b[channel] * fx;
        let bottom = c[channel] * (1.0 - fx) + d[channel] * fx;
        (top * (1.0 - fy) + bottom * fy).round().clamp(0.0, 255.0) as u8
    })
}

/// Smooth random values in 0–1 with features about one unit wide, summed
/// over three octaves for a rough, paper-like look. The random values at
/// lattice points are precomputed over an area, so sampling costs lookups.
struct Field {
    octaves: Vec<Lattice>,
}

/// Random values at the integer points of an area, for one octave.
struct Lattice {
    frequency: f64,
    x0: i64,
    y0: i64,
    columns: usize,
    values: Vec<f32>,
}

impl Field {
    /// The field for `seed`, ready to sample inside `area` (field units).
    fn new(seed: u64, area: kurbo::Rect) -> Self {
        let octaves = (0..3)
            .map(|octave| {
                let frequency = f64::from(1u32 << octave);
                let x0 = (area.x0 * frequency).floor() as i64 - 1;
                let y0 = (area.y0 * frequency).floor() as i64 - 1;
                let x1 = (area.x1 * frequency).ceil() as i64 + 2;
                let y1 = (area.y1 * frequency).ceil() as i64 + 2;
                let columns = (x1 - x0).max(1) as usize;
                let rows = (y1 - y0).max(1) as usize;
                let values = (0..rows)
                    .flat_map(|row| (0..columns).map(move |column| (column, row)))
                    .map(|(column, row)| {
                        unit(hash(x0 + column as i64, y0 + row as i64, seed + octave)) as f32
                    })
                    .collect();
                Lattice {
                    frequency,
                    x0,
                    y0,
                    columns,
                    values,
                }
            })
            .collect();
        Self { octaves }
    }

    /// The field's value at `(x, y)`, in 0–1.
    fn at(&self, x: f64, y: f64) -> f64 {
        let mut total = 0.0;
        let mut weight = 0.5;
        let mut weights = 0.0;
        for lattice in &self.octaves {
            total += lattice.at(x * lattice.frequency, y * lattice.frequency) * weight;
            weights += weight;
            weight *= 0.5;
        }
        total / weights
    }
}

impl Lattice {
    fn at(&self, x: f64, y: f64) -> f64 {
        let (fx0, fy0) = (x.floor(), y.floor());
        let ease = |t: f64| t * t * (3.0 - 2.0 * t);
        let (fx, fy) = (ease(x - fx0), ease(y - fy0));
        let rows = self.values.len() / self.columns;
        let column = ((fx0 as i64 - self.x0).max(0) as usize).min(self.columns - 2);
        let row = ((fy0 as i64 - self.y0).max(0) as usize).min(rows.saturating_sub(2));
        let value =
            |dx: usize, dy: usize| f64::from(self.values[(row + dy) * self.columns + column + dx]);
        let top = value(0, 0) * (1.0 - fx) + value(1, 0) * fx;
        let bottom = value(0, 1) * (1.0 - fx) + value(1, 1) * fx;
        top * (1.0 - fy) + bottom * fy
    }
}

/// A well-mixed 64-bit hash of a grid point.
fn hash(x: i64, y: i64, seed: u64) -> u64 {
    let mut value = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ seed.wrapping_mul(0x1656_67B1_9E37_79F9);
    value ^= value >> 33;
    value = value.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    value ^= value >> 33;
    value = value.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    value ^ (value >> 33)
}

/// A hash as a number in 0–1.
fn unit(hash: u64) -> f64 {
    (hash >> 11) as f64 / (1u64 << 53) as f64
}

/// A saturated color at `hue` (0–6 around the color wheel).
fn hue_rgb(hue: f64) -> [u8; 3] {
    let part = |offset: f64| {
        let k = (offset + hue) % 6.0;
        let value = 1.0 - (k.min(4.0 - k).clamp(0.0, 1.0));
        (value * 255.0).round() as u8
    };
    [part(5.0), part(3.0), part(1.0)]
}

/// `a × b / 255`, rounded.
fn mul(a: u8, b: u8) -> u8 {
    let product = u16::from(a) * u16::from(b) + 128;
    ((product + (product >> 8)) >> 8) as u8
}
