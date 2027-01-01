// Read the pages that are only pictures, and lay the words over them as invisible text.
// The recognizer is an optional part of a build. Its files come from this site alone.
import { $, call, change, status } from "./engine.js";
import { doc } from "./pages.js";
import { refresh } from "./edit.js";
import { enter } from "./redact.js";

// How much there is to download, or 0 when this build or browser cannot read pages.
// It takes about 600 MB of memory, so phones are left out.
const size = fetch("assets/ocr.size").then(async (response) =>
  crossOriginIsolated && matchMedia("(pointer: fine)").matches && response.ok ? Number(await response.text()) : 0,
).catch(() => 0);

let job;

export async function offer(pages) {
  const owner = doc;
  const bytes = await size;
  if (owner !== doc || job) return;
  $("ocr").hidden = !bytes || !pages.length || Boolean(doc.state.fixed);
  $("ocr-about").textContent = `画像だけのページが ${pages.length} ページあります。文字を読み取ると、検索、候補の検出、書き出しに使えます。初めて使うときに約 ${Math.ceil(bytes / 1e6)} MB を読み込みます。PDF は送信しません。`;
}

// Settles once the page being read has been dropped and the document is at rest.
export async function stop() {
  if (!job) return;
  job.stopped = true;
  job.recognizer?.dispose();
  await job.done;
}

const threads = () => new Promise((resolve) => {
  const probe = new Worker("nested.js", { type: "module" });
  const settle = (nested) => {
    probe.terminate();
    resolve(nested ? Math.min(4, navigator.hardwareConcurrency) : 1);
  };
  probe.onmessage = ({ data }) => settle(data);
  probe.onerror = () => settle(false);
});

async function grayscale(png) {
  const image = await createImageBitmap(new Blob([png], { type: "image/png" }));
  const { width, height } = image;
  const canvas = new OffscreenCanvas(width, height).getContext("2d", { willReadFrequently: true });
  canvas.drawImage(image, 0, 0);
  const { data } = canvas.getImageData(0, 0, width, height);
  const gray = new Uint8Array(width * height);
  for (let i = 0; i < gray.length; i += 1) {
    gray[i] = (data[i * 4] * 77 + data[i * 4 + 1] * 150 + data[i * 4 + 2] * 29) >> 8;
  }
  return { gray, width, height };
}

// Returns the page's lines in points from its lower left corner, in reading order.
async function read(recognizer, page) {
  const { gray, width, height } = await grayscale(await call("page", page));
  const { stages } = await recognizer.recognizePage(gray, width, height);
  const [sx, sy] = [doc.sizes[page][0] / width, doc.sizes[page][1] / height];
  return stages.reading_order.filter(({ text }) => text.trim()).map(({ text, bbox: [left, top, right, bottom] }) => ({
    text,
    bounds: [[left * sx, (height - bottom) * sy], [(right - left) * sx, (bottom - top) * sy]],
  }));
}

async function run(job) {
  const say = (message) => { $("ocr-progress").textContent = message; };
  const others = [...$("panel").children].filter((part) => part !== $("ocr"));
  const changes = [];
  let message;
  for (const part of others) part.inert = true;
  $("ocr-start").textContent = "やめる";
  status();
  try {
    say("読み取りの準備をしています");
    const pages = [];
    for (let page = 0; page < doc.sizes.length; page += 1) {
      if (!(await call("contents", page)).lines.length) pages.push(page);
    }
    const { createRecognizer } = await import("./ocr/ndlocr.js");
    job.recognizer = await createRecognizer({
      modelBaseUrl: "ocr/models/", modelSet: "v2", numThreads: await threads(),
    });
    for (const [at, page] of pages.entries()) {
      if (job.stopped) break;
      say(`${pages.length} ページのうち ${at + 1} ページ目を読み取っています`);
      const lines = await read(job.recognizer, page);
      if (job.stopped || !lines.length) continue;
      await change("edit", { text_layer: { page, lines } });
      changes.push(page);
      doc.read = true;
    }
  } catch (error) {
    if (!job.stopped) message = `読み取れませんでした。${error.message}`;
  }
  job.recognizer?.dispose();
  const done = `${changes.length} ページの文字を読み取りました。読み違いや位置のずれがあるため、原本と見比べてください。`;
  try {
    if (changes.length) await refresh();
    status([changes.length && done, message].filter(Boolean).join("") || (job.stopped ? "" : "文字は見つかりませんでした"));
  } catch (error) {
    status(error.message);
  }
  for (const part of others) part.inert = false;
  $("ocr-start").textContent = "文字を読み取る";
  say("");
  return changes.length;
}

$("ocr-start").onclick = async () => {
  if (job) return stop();
  job = {};
  job.done = run(job).finally(() => { job = undefined; });
  const changed = await job.done;
  if (changed && !$("redact").hidden) enter();
};
