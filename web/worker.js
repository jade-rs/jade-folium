// PDF work runs here so that the page stays responsive. Nothing is sent over the network
// after the engine's own files have loaded.
import init, { install, Reader } from "./folium_web.js";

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
const commands = {
  open(bytes) {
    const next = new Reader(bytes);
    reader?.free();
    reader = next;
    return { sizes: JSON.parse(reader.sizes()) };
  },
  audit: () => JSON.parse(reader.audit()),
  page: (page) => reader.page(page),
  candidates: () => JSON.parse(reader.candidates()),
  find: (words) => JSON.parse(reader.find(words)),
  cover: (areas) => JSON.parse(reader.cover(JSON.stringify(areas))),
  redact({ areas, images, fill }) {
    const done = reader.redact(JSON.stringify(areas), images, fill);
    try {
      return { pdf: done.bytes(), report: JSON.parse(done.report()) };
    } finally {
      done.free();
    }
  },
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
