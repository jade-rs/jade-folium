// Run the built engine through what the page does, and time it.
//   node web/smoke.mjs <pdf> <Japanese font file> [folder for the results]
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { Reader, initSync, install, supply_font } from "./dist/folium_web.js";

const [pdf, font, out] = process.argv.slice(2);
const dist = new URL("dist/", import.meta.url);
const timed = (name, work) => {
  const from = performance.now();
  const result = work();
  console.log(`${name.padEnd(28)}${(performance.now() - from).toFixed(0).padStart(7)} ms`);
  return result;
};
const keep = (name, bytes) => {
  if (!out) return;
  mkdirSync(out, { recursive: true });
  writeFileSync(join(out, name), bytes);
};

const wasm = timed("compile and start", () =>
  initSync({ module: readFileSync(new URL("folium_web_bg.wasm", dist)) }));
timed("install fonts and cmaps", () => assert(install(
  readFileSync(new URL("assets/fonts.bin", dist)), readFileSync(new URL("assets/cmaps.bin", dist)))));

const file = readFileSync(pdf);
const reader = timed("open", () => new Reader(file));
const pages = JSON.parse(reader.state()).sizes.length;
timed("audit", () => reader.audit());
const candidates = JSON.parse(timed("candidates", () => reader.candidates()));
keep("page.png", timed("draw page 1", () => reader.page(0)));
timed(`draw all ${pages} pages`, () => { for (let i = 0; i < pages; i += 1) reader.page(i); });

// Japanese needs a font, and nothing may change when there is none.
const bounds = [[60, 60], [300, 24]];
const style = { font: "gothic", size: 12, color: [0, 0, 0], align: "left", vertical: false };
const note = JSON.stringify({ add_text: { page: 0, bounds, text: "追記しました", style } });
assert.throws(() => reader.edit(note));
assert.equal(JSON.parse(reader.state()).undo, false);

assert.throws(() => supply_font(readFileSync(pdf)));
timed("read the Japanese font", () => supply_font(readFileSync(font)));
timed("add text", () => reader.edit(note));
assert.equal(JSON.parse(reader.find("追記しました")).length, 1);
timed("undo", () => assert(reader.undo()));
assert.equal(JSON.parse(reader.find("追記しました")).length, 0);
assert(reader.redo());
const edited = timed("check and save", () => reader.save());
keep("edited.pdf", edited);

const original = new Reader(file);
const comparison = timed("compare", () => original.compare(edited));
const changes = JSON.parse(comparison.changes());
assert.equal(changes.length, 1);
assert(changes[0].added.some((line) => line.includes("追記しました")));
assert(comparison.page(0).length);

const areas = candidates.flatMap(({ page, areas }) => areas.map((bounds) => ({ page, bounds })));
if (areas.length) {
  for (const [fill, label] of [["black", ""], ["white", "非開示"]]) {
    const done = timed(`redact ${areas.length} areas ${label}`, () =>
      reader.redact(JSON.stringify(areas), false, JSON.stringify({ fill, label })));
    const { labels } = JSON.parse(done.report());
    const bytes = done.bytes();
    keep(`redacted-${fill}.pdf`, bytes);
    assert.equal(JSON.parse(new Reader(bytes).find("非開示")).length, labels);
    assert.equal(labels > 0, label !== "");
  }
}
timed("check amounts", () => reader.check());
for (const format of ["docx", "md", "xlsx"]) {
  try {
    keep(`exported.${format}`, timed(`export ${format}`, () => reader.export(format)));
  } catch (error) {
    console.log(`  ${format}: ${error.message}`);
  }
}
console.log(`memory ${(wasm.memory.buffer.byteLength / 2 ** 20).toFixed(0)} MiB`);
