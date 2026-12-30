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
    return { sizes: JSON.parse(reader.sizes()), lines: JSON.parse(reader.lines()) };
  },
  audit: () => JSON.parse(reader.audit()),
  page: (page) => reader.page(page),
  redact: (areas) => reader.redact(JSON.stringify(areas)),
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
