// PDF work runs here so that the page stays responsive. Nothing is sent over the network
// after the engine's own files have loaded.
import init, { install, Reader, supply_font } from "./folium_web.js";

const load = async (path) => {
  const response = await fetch(path);
  if (!response.ok) throw new Error(`${path} を読み込めません`);
  return new Uint8Array(await response.arrayBuffer());
};

const ready = Promise.all([load("assets/fonts.bin"), load("assets/cmaps.bin"), init()]).then(
  ([fonts, cmaps]) => {
    if (!install(fonts, cmaps)) throw new Error("PDF エンジンを準備できません");
  },
);

let reader;
let comparison;
const release = () => {
  comparison?.free();
  comparison = undefined;
};

const changes = {
  edit: (edit) => reader.edit(JSON.stringify(edit)),
  mark: ({ page, mark, color, note }) => reader.mark(page, JSON.stringify(mark), new Float32Array(color), note),
  insert: ({ at, file }) => reader.insert(at, file),
  add_image: ({ page, bounds, file }) => reader.add_image(page, JSON.stringify(bounds), file),
  replace_image: ({ page, index, file }) => reader.replace_image(page, index, file),
  undo: () => { reader.undo(); },
  redo: () => { reader.redo(); },
};

const commands = {
  open(bytes) {
    const next = new Reader(bytes);
    release();
    reader?.free();
    reader = next;
    return JSON.parse(reader.state());
  },
  font: (bytes) => supply_font(bytes),
  state: () => JSON.parse(reader.state()),
  audit: () => JSON.parse(reader.audit()),
  page: (page) => reader.page(page),
  candidates: () => JSON.parse(reader.candidates()),
  find: (words) => JSON.parse(reader.find(words)),
  cover: (areas) => JSON.parse(reader.cover(JSON.stringify(areas))),
  redact({ areas, images, look }) {
    const done = reader.redact(JSON.stringify(areas), images, JSON.stringify(look));
    try {
      return { pdf: done.bytes(), report: JSON.parse(done.report()) };
    } finally {
      done.free();
    }
  },
  contents: (page) => JSON.parse(reader.contents(page)),
  style: ({ page, bounds }) => JSON.parse(reader.style(page, JSON.stringify(bounds))),
  change: ({ name, argument }) => changes[name](argument),
  save: () => reader.save(),
  export: (format) => reader.export(format),
  check: () => JSON.parse(reader.check()),
  compare(bytes) {
    release();
    comparison = reader.compare(bytes);
    return JSON.parse(comparison.changes());
  },
  compared: (page) => comparison.page(page),
};

onmessage = async ({ data: { id, command, argument } }) => {
  try {
    await ready;
    postMessage({ id, result: commands[command](argument) });
  } catch (error) {
    // A trap leaves the WebAssembly instance unusable. The page starts a new worker.
    const fatal = error instanceof WebAssembly.RuntimeError;
    postMessage({ id, fatal, error: fatal ? "この PDF は処理できませんでした" : error.message });
  }
};
