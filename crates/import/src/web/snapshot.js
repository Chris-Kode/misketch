// Describes the rendered page for import_page (see page.rs): one tree of boxes
// in page coordinates, with colors, gradients and shadows already parsed, so
// that nothing outside the browser has to read CSS.
(async () => {
  const MOST_ELEMENTS = 4000;
  const MOST_IMAGES = 80;
  // Deeper elements are listed beside their parents (positions are the
  // page's, so nothing moves), which keeps the JSON within what readers nest.
  const DEEPEST = 40;
  const wait = (ms) => new Promise((done) => setTimeout(done, ms));

  // Scroll through once so content that loads on sight is there.
  const height = () => document.documentElement.scrollHeight;
  for (let y = 0; y < Math.min(height(), 20000); y += window.innerHeight) {
    window.scrollTo(0, y);
    await wait(40);
  }
  window.scrollTo(0, 0);
  await document.fonts.ready;
  await wait(500);

  // The browser converts any CSS color, in any color space, to sRGB.
  const swatch = document.createElement("canvas");
  swatch.width = swatch.height = 1;
  const context = swatch.getContext("2d", { willReadFrequently: true });
  const colors = new Map();
  const color = (css) => {
    if (!css || css === "transparent" || css === "none") return null;
    if (colors.has(css)) return colors.get(css);
    context.clearRect(0, 0, 1, 1);
    context.fillStyle = "#00000000";
    context.fillStyle = css;
    context.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = context.getImageData(0, 0, 1, 1).data;
    const hex = (value) => value.toString(16).padStart(2, "0");
    const result = a === 0 ? null : "#" + hex(r) + hex(g) + hex(b) + (a < 255 ? hex(a) : "");
    colors.set(css, result);
    return result;
  };

  // Splits at commas that are not inside parentheses.
  const split = (list) => {
    const parts = [];
    let depth = 0;
    let from = 0;
    for (let at = 0; at < list.length; at++) {
      if (list[at] === "(") depth++;
      else if (list[at] === ")") depth--;
      else if (list[at] === "," && depth === 0) {
        parts.push(list.slice(from, at).trim());
        from = at + 1;
      }
    }
    parts.push(list.slice(from).trim());
    return parts;
  };

  const length = (text) => parseFloat(text) || 0;

  const gradient = (layer) => {
    const match = /^(repeating-)?(linear|radial)-gradient\((.*)\)$/s.exec(layer);
    if (!match) return null;
    const parts = split(match[3]);
    let angle = 180;
    const direction = parts[0];
    if (/deg$|turn$|rad$/.test(direction)) {
      angle = parseFloat(direction) * (direction.endsWith("turn") ? 360 : direction.endsWith("rad") ? 180 / Math.PI : 1);
      parts.shift();
    } else if (direction.startsWith("to ")) {
      const sides = { top: 0, right: 90, bottom: 180, left: 270, "top right": 45, "right top": 45, "bottom right": 135, "right bottom": 135, "bottom left": 225, "left bottom": 225, "top left": 315, "left top": 315 };
      angle = sides[direction.slice(3)] ?? 180;
      parts.shift();
    } else if (/^(circle|ellipse|closest|farthest|at )/.test(direction)) {
      parts.shift();
    }
    const stops = [];
    for (const part of parts) {
      const at = /\s(-?[\d.]+)%$/.exec(part);
      const value = color(at ? part.slice(0, at.index) : part.replace(/\s-?[\d.]+px$/, ""));
      stops.push([at ? parseFloat(at[1]) / 100 : null, value ?? "#00000000"]);
    }
    if (stops.length < 2) return null;
    if (stops[0][0] === null) stops[0][0] = 0;
    if (stops[stops.length - 1][0] === null) stops[stops.length - 1][0] = 1;
    for (let index = 1; index < stops.length; index++) {
      if (stops[index][0] !== null) continue;
      let next = index;
      while (stops[next][0] === null) next++;
      const step = (stops[next][0] - stops[index - 1][0]) / (next - index + 1);
      stops[index][0] = stops[index - 1][0] + step;
    }
    return { radial: match[2] === "radial", angle, stops };
  };

  const shadows = (list) => {
    if (!list || list === "none") return [];
    return split(list).flatMap((part) => {
      const inset = /\binset\b/.test(part);
      let rest = part.replace(/\binset\b/, "").trim();
      const paint = /(?:rgba?|hsla?|oklch|oklab|lab|lch|color)\([^)]*\)|#[0-9a-f]+/i.exec(rest);
      const value = color(paint ? paint[0] : "black");
      if (paint) rest = rest.replace(paint[0], "");
      const [x = 0, y = 0, blur = 0, spread = 0] = rest.trim().split(/\s+/).map(length);
      return value ? [{ x, y, blur, spread, color: value, inset }] : [];
    });
  };

  const images = new Set();
  const image = (source, fit) => {
    if (!source || (images.size >= MOST_IMAGES && !images.has(source))) return null;
    images.add(source);
    return { source, fit };
  };

  const boxOf = (rect) => ({
    x: rect.left + window.scrollX,
    y: rect.top + window.scrollY,
    w: rect.width,
    h: rect.height,
  });

  const nameOf = (element) => {
    const label = element.getAttribute("aria-label") || element.id;
    if (label) return label.slice(0, 40);
    const tag = element.tagName.toLowerCase();
    const named = { button: "Button", nav: "Nav", header: "Header", footer: "Footer", main: "Main", section: "Section", aside: "Aside", form: "Form", img: "Image", svg: "Icon", input: "Input", textarea: "Input", select: "Select", ul: "List", ol: "List", li: "Item", a: "Link", table: "Table" };
    if (named[tag]) return named[tag];
    const first = typeof element.className === "string" ? element.className.trim().split(/\s+/)[0] : "";
    return /^[a-z][a-z0-9_-]{2,30}$/i.test(first) ? first : tag;
  };

  const textStyle = (style) => {
    const size = length(style.fontSize);
    return {
      family: split(style.fontFamily)[0].replace(/^["']|["']$/g, ""),
      size,
      weight: parseInt(style.fontWeight, 10) || 400,
      italic: style.fontStyle !== "normal",
      color: color(style.color),
      line_height: style.lineHeight === "normal" ? null : length(style.lineHeight),
      letter_spacing: style.letterSpacing === "normal" ? 0 : length(style.letterSpacing),
      align: style.textAlign,
      underline: style.textDecorationLine.includes("underline"),
      strikethrough: style.textDecorationLine.includes("line-through"),
      transform: style.textTransform,
    };
  };

  // The text of a range as it shows: its box and how many lines it takes.
  const measured = (range, characters, style) => {
    const rects = [...range.getClientRects()].filter((rect) => rect.width > 0 && rect.height > 0);
    if (!characters || rects.length === 0) return null;
    const bounds = range.getBoundingClientRect();
    const tops = new Set(rects.map((rect) => Math.round((rect.top + rect.height / 2) / 4)));
    const line = style.lineHeight === "normal" ? length(style.fontSize) * 1.2 : length(style.lineHeight);
    const lines = Math.min(tops.size, Math.max(1, Math.round(bounds.height / Math.max(line, 1))));
    return { characters, lines, ...boxOf(bounds), ...textStyle(style) };
  };

  // An element whose content is only words: text nodes and inline elements
  // that draw no box of their own.
  const onlyWords = (element) =>
    [...element.childNodes].every((node) => {
      if (node.nodeType !== Node.ELEMENT_NODE) return true;
      if (node.tagName === "BR") return true;
      if (["IMG", "SVG", "INPUT", "BUTTON", "SELECT", "TEXTAREA", "VIDEO", "CANVAS", "IFRAME"].includes(node.tagName.toUpperCase())) return false;
      const style = getComputedStyle(node);
      return (
        style.display === "inline" &&
        style.backgroundImage === "none" &&
        color(style.backgroundColor) === null &&
        length(style.borderTopWidth) + length(style.borderBottomWidth) === 0 &&
        onlyWords(node)
      );
    });

  // An SVG keeps how CSS painted it, written as attributes.
  const drawing = (element, rect) => {
    const copy = element.cloneNode(true);
    const originals = [element, ...element.querySelectorAll("*")];
    const copies = [copy, ...copy.querySelectorAll("*")];
    originals.forEach((original, index) => {
      const style = getComputedStyle(original);
      for (const property of ["fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin", "fill-rule", "opacity"]) {
        let value = style.getPropertyValue(property);
        // The SVG reader knows sRGB only.
        if ((property === "fill" || property === "stroke") && value !== "none" && !value.startsWith("url(")) value = color(value) ?? "none";
        if (value && !value.startsWith("url(")) copies[index].setAttribute(property, value);
      }
      copies[index].removeAttribute("style");
      copies[index].removeAttribute("class");
    });
    copy.setAttribute("xmlns", "http://www.w3.org/2000/svg");
    copy.setAttribute("width", rect.width);
    copy.setAttribute("height", rect.height);
    return new XMLSerializer().serializeToString(copy);
  };

  let count = 0;
  const describe = (element, depth) => {
    if (count >= MOST_ELEMENTS) return [];
    const tag = element.tagName.toUpperCase();
    if (["SCRIPT", "STYLE", "NOSCRIPT", "TEMPLATE", "META", "LINK", "BR"].includes(tag)) return [];
    const style = getComputedStyle(element);
    if (style.display === "none" || Number(style.opacity) === 0) return [];
    const rect = element.getBoundingClientRect();
    const box = boxOf(rect);
    // Kept off the page for screen readers.
    if (box.x + box.w <= 0 || box.y + box.h <= 0 || (box.w <= 1 && box.h <= 1 && style.overflow === "hidden")) return [];
    const shown = style.visibility !== "hidden";
    count++;

    const node = { name: nameOf(element), ...box, children: [] };
    if (shown) {
      node.fill = color(style.backgroundColor);
      for (const layer of split(style.backgroundImage)) {
        const url = /^url\(["']?(.*?)["']?\)$/.exec(layer);
        if (url) node.image = image(url[1], style.backgroundSize === "contain" ? "contain" : "cover");
        else node.gradient = node.gradient ?? gradient(layer);
      }
      const sides = ["Top", "Right", "Bottom", "Left"];
      const widths = sides.map((side) => (style[`border${side}Style`] === "none" ? 0 : length(style[`border${side}Width`])));
      const side = widths.findIndex((width) => width > 0);
      if (side >= 0) {
        const paint = color(style[`border${sides[side]}Color`]);
        if (paint) node.border = { widths, color: paint };
      }
      // An outline drawn inside the box looks like an inside border.
      const outline = length(style.outlineWidth);
      if (!node.border && style.outlineStyle !== "none" && outline > 0 && length(style.outlineOffset) < 0) {
        const paint = color(style.outlineColor);
        if (paint) node.border = { widths: [outline, outline, outline, outline], color: paint };
      }
      const corners = ["TopLeft", "TopRight", "BottomRight", "BottomLeft"];
      node.radius = corners.map((corner) => {
        const value = style[`border${corner}Radius`].split(" ")[0];
        const radius = value.endsWith("%") ? (parseFloat(value) / 100) * Math.min(box.w, box.h) : length(value);
        return Math.min(radius, Math.min(box.w, box.h) / 2);
      });
      node.shadows = shadows(style.boxShadow);
    }
    node.opacity = Number(style.opacity);
    node.clip = style.overflowX !== "visible" || style.overflowY !== "visible";

    if (tag === "SVG") {
      if (shown && box.w > 0 && box.h > 0) node.svg = drawing(element, rect);
      return [node];
    }
    if (tag === "IMG") {
      if (shown) node.image = image(element.currentSrc || element.src, style.objectFit === "contain" ? "contain" : "cover");
      return [node];
    }
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
      const value = tag === "SELECT" ? element.selectedOptions[0]?.text : element.type === "password" ? "" : element.value;
      const characters = ["checkbox", "radio", "hidden", "range", "color"].includes(element.type) ? "" : value || element.placeholder || "";
      if (shown && characters) {
        const lines = tag === "TEXTAREA" ? 2 : 1;
        const text = textStyle(style);
        const line = text.line_height ?? text.size * 1.2;
        const left = length(style.paddingLeft) + length(style.borderLeftWidth);
        const top = tag === "TEXTAREA" ? length(style.paddingTop) + length(style.borderTopWidth) : (box.h - line) / 2;
        if (!value) text.color = color(getComputedStyle(element, "::placeholder").color) ?? text.color;
        node.text = { characters, lines, x: box.x + left, y: box.y + top, w: box.w - left * 2, h: line * lines, ...text };
      }
      return [node];
    }
    if (tag === "IFRAME" || tag === "VIDEO" || tag === "CANVAS") {
      node.fill = node.fill ?? "#d9d9d9";
      return [node];
    }

    if (onlyWords(element) && element.innerText?.trim()) {
      if (shown) {
        const range = document.createRange();
        range.selectNodeContents(element);
        // innerText applies text-transform; the layer stores what was written.
        const characters = (style.textTransform === "none" ? element.innerText : element.textContent.replace(/\s+/g, " ")).trim();
        node.text = measured(range, characters, style);
        if (node.text) {
          const inset = (side) => length(style[`padding${side}`]) + length(style[`border${side}Width`]);
          // When the element's content box is just its lines, that box says
          // where the lines are better than the letters in them do.
          const height = box.h - inset("Top") - inset("Bottom");
          const line = node.text.line_height ?? node.text.size * 1.21;
          if (Math.abs(height - node.text.lines * line) <= 3) {
            node.text.y = box.y + inset("Top");
            node.text.h = height;
          }
          // Wrapped text wraps in the content box, which is wider than its
          // longest line.
          const width = box.w - inset("Left") - inset("Right");
          if (node.text.lines > 1 && width > 0) {
            node.text.x = box.x + inset("Left");
            node.text.w = width;
          }
        }
      }
      return [node];
    }

    const children = element.shadowRoot ? element.shadowRoot.childNodes : element.childNodes;
    for (const child of children) {
      if (child.nodeType === Node.ELEMENT_NODE) {
        node.children.push(...describe(child, depth + 1));
      } else if (child.nodeType === Node.TEXT_NODE && shown) {
        const characters = child.textContent.replace(/\s+/g, " ").trim();
        const range = document.createRange();
        range.selectNodeContents(child);
        const text = measured(range, characters, style);
        if (text) node.children.push({ name: characters.slice(0, 40), x: text.x, y: text.y, w: text.w, h: text.h, opacity: 1, text, children: [] });
      }
    }
    // An element with no size of its own (display: contents) passes its
    // children on.
    if (box.w <= 0 || box.h <= 0) return node.children;
    return depth < DEEPEST ? [node] : [{ ...node, children: [] }, ...node.children];
  };

  const body = document.body ? describe(document.body, 0) : [];
  const root = document.documentElement;
  return {
    url: location.href,
    title: document.title,
    width: window.innerWidth,
    height: Math.min(Math.max(root.scrollHeight, window.innerHeight), 30000),
    background: color(getComputedStyle(root).backgroundColor) ?? (document.body ? color(getComputedStyle(document.body).backgroundColor) : null),
    elements: body,
    sources: [...images],
    images: {},
  };
})()
