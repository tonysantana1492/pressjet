import { pdf } from "@react-pdf/renderer";

const node = (type, properties, children) => ({ type, properties, children });

function mergeStyle(value) {
  if (!value) return {};
  if (Array.isArray(value)) return Object.assign({}, ...value.map(mergeStyle));
  if (typeof value !== "object") throw new TypeError("Expected a react-pdf style object");
  return value;
}

function select(props, names) {
  return Object.fromEntries(names.filter((name) => props[name] !== undefined)
    .map((name) => [name, props[name]]));
}

function convert(input, href) {
  const { type, props, style, children } = input;
  if (props?.render != null) throw new TypeError("react-pdf render callbacks require its layout engine");
  if (type === "TEXT_INSTANCE") return input.value;
  if (type === "DOCUMENT") {
    const properties = select(props, ["title", "author"]);
    if (props.language !== undefined) properties.lang = props.language;
    if (props.creationDate !== undefined) properties.created = props.creationDate.toISOString();
    return node("document", properties, children.map((child) => convert(child)));
  }

  const nativeStyle = mergeStyle(style);
  const properties = select(props, ["id", "fixed", "break", "wrap"]);
  if (Object.keys(nativeStyle).length) properties.style = nativeStyle;
  if (type === "PAGE") {
    const orientation = props.orientation ?? "portrait";
    if (orientation !== "portrait" && orientation !== "landscape") {
      throw new TypeError("Use portrait or landscape react-pdf page orientation");
    }
    const size = props.size ?? "A4";
    if (typeof size === "string" && ["A4", "A5", "LETTER", "LEGAL"].includes(size.toUpperCase())) {
      properties.size = size.toUpperCase() + (orientation === "landscape" ? " landscape" : "");
    } else {
      const dimensions = Array.isArray(size) ? size : [size?.width, size?.height];
      if (dimensions.length !== 2 || dimensions.some((value) => !Number.isFinite(value) || value <= 0)) {
        throw new TypeError("Use A4, A5, LETTER, LEGAL or two positive page dimensions in points");
      }
      const ordered = orientation === "landscape" ? [...dimensions].reverse() : dimensions;
      properties.size = ordered.join(" ");
    }
    const blocks = children.map((child) => convert(child));
    if (props.id) blocks.unshift(node("view", { id: props.id, style: { height: 0 } }, []));
    return node("page", select(properties, ["style", "size"]),
      props.wrap === false ? [node("view", { wrap: false }, blocks)] : blocks);
  }
  if (type === "LINK") {
    const destination = props.src ?? props.href;
    if (typeof destination !== "string" || !/^(https?:\/\/|#)/.test(destination)) {
      throw new TypeError("A react-pdf Link requires an HTTP(S) URL or a #destination");
    }
    const hasBlock = children.some((child) => child.type === "IMAGE" || child.type === "VIEW");
    if (hasBlock) {
      if (children.some((child) => child.type === "TEXT_INSTANCE")) {
        throw new TypeError("Wrap loose text in Text when it shares a Link with a view or image");
      }
      return node("view", properties, children.map((child) => convert(child, destination)));
    }
    return node("text", { ...properties, href: destination }, children.map((child) => convert(child, destination)));
  }
  if (type === "IMAGE") {
    const source = props.src ?? props.source;
    if (typeof source !== "string" || !/^data:image\/(?:png|jpeg);base64,/.test(source)) {
      throw new TypeError("Use an embedded PNG or JPEG data URL for a react-pdf Image");
    }
    if (href !== undefined) properties.href = href;
    if (props.alt !== undefined) properties.alt = props.alt;
    return node("image", { ...properties, src: source }, []);
  }
  if (type === "TEXT" && href !== undefined) properties.href = href;
  if (type === "VIEW" || type === "TEXT") {
    return node(type.toLowerCase(), properties, children.map((child) => convert(child, href)));
  }
  throw new TypeError(`Unsupported react-pdf primitive: ${type}`);
}

/** Convert a React element tree to the PressJet document format using react-pdf's reconciler. */
export async function toDocument(element) {
  const instance = pdf();
  await new Promise((resolve) => instance.updateContainer(element, resolve));
  if (instance.container.document?.type !== "DOCUMENT") {
    throw new TypeError("The root of a react-pdf tree must be a Document");
  }
  return convert(instance.container.document);
}

/** Render a React element tree with PressJet without invoking react-pdf's PDF writer. */
export async function renderPdf(renderer, element) {
  return renderer.renderDocument(await toDocument(element));
}
