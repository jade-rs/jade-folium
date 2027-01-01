// Edit the PDF: pick something on a page, then choose in the panel what happens to it.
import { $, busy, call, change, download, element, onFile, pagesText, withFont } from "./engine.js";
import { currentPage, doc, finding, layPages, pageElement, place } from "./pages.js";

const RED = [0.8, 0.1, 0.1];
const YELLOW = [1, 0.87, 0.2];
const COLORS = { black: [0, 0, 0], red: RED, blue: [0.1, 0.25, 0.7], white: [1, 1, 1] };

// What is picked: `{kind, page, areas, ...}`. Kinds are text, area, picture, note and field.
let target;
// The style of the picked text before the person changed anything.
let picked;

export function enter() {
  $("edit-fixed").textContent = doc.state.fixed ?? "";
  $("edit-body").hidden = Boolean(doc.state.fixed);
  show();
}
export const leave = () => pick(undefined);

function show() {
  const { undo, redo, fields } = doc.state;
  $("undo").disabled = $("keep").disabled = !undo;
  $("redo").disabled = !redo;
  $("fields").hidden = !fields.length;
}

// Apply a change and show the document as it is afterwards.
const revise = (message, name, argument, text = "") => busy(message, async () => {
  const fonts = await withFont(text, () => change(name, argument));
  const dropped = doc.areas.length;
  await refresh();
  return [
    fonts?.length && `原本の書体にない文字があるため、${fonts.join("、")} を使いました。`,
    dropped && "内容が変わったため、墨消しの選択を外しました。",
  ].filter(Boolean).join("");
});
const apply = (edit, text) => revise("編集を反映しています", "edit", edit, text);

export async function refresh() {
  doc.state = await call("state");
  doc.contents.clear();
  for (const area of [...doc.areas]) area.remove();
  document.querySelectorAll(".leak").forEach((mark) => mark.remove());
  $("checks").replaceChildren();
  pick(undefined);
  layPages(doc.state.sizes);
  show();
}

export const unsaved = () => doc?.state.undo && doc.saved !== doc.version;

const holds = ([[x, y], [w, h]], [px, py]) => x <= px && px <= x + w && y <= py && py <= y + h;
const middle = ([[x, y], [w, h]]) => [x + w / 2, y + h / 2];

function contents(page) {
  if (!doc.contents.has(page)) doc.contents.set(page, call("contents", page));
  return doc.contents.get(page);
}

// How far a point is from a box.
const distance = ([[x, y], [w, h]], [px, py]) =>
  Math.hypot(Math.max(x - px, 0, px - x - w), Math.max(y - py, 0, py - y - h));

// Picks what was pressed, or else the nearest thing within `reach`.
export const point = (page, at, reach) => busy("", async () => {
  const { lines, runs, paragraphs, pictures, notes } = await contents(page);
  const things = [
    ...doc.state.fields.filter((f) => f.page === page && f.bounds)
      .map((field) => [{ kind: "field", page, areas: [field.bounds], field }, field.value]),
    ...notes.map(({ bounds, index, text }) => [{ kind: "note", page, areas: [bounds], index, text }]),
    ...paragraphs.map(([areas, text]) => [{ kind: "text", page, areas, paragraph: true }, text]),
    ...lines.map(({ bounds, text }) => [{ kind: "text", page, areas: [bounds] }, text]),
    ...pictures.toReversed().map(({ bounds, index, fixed }) => [{ kind: "picture", page, areas: [bounds], index, fixed }]),
  ];
  let best = [];
  let least = reach;
  for (const thing of things) {
    const far = Math.min(...thing[0].areas.map((bounds) => distance(bounds, at)));
    if (far < least) [best, least] = [thing, far];
  }
  const [found, text] = best;
  if (found?.kind === "text" && !found.paragraph) {
    const [[x, y], [w, h]] = found.areas[0];
    const around = [[x - 0.5, y - 0.5], [w + 1, h + 1]];
    const held = runs.filter((r) => r.text.trim() && holds(around, middle(r.bounds)));
    if (held.length === 1 && !held[0].blocked) found.run = held[0].index;
  }
  await pick(found, text);
});

export const area = (page, bounds, from, to) => busy("", async () => {
  if (target?.kind === "picture" && target.page === page && !target.fixed && holds(target.areas[0], from)) {
    const [[x, y], [w, h]] = target.areas[0];
    const [width, height] = doc.sizes[page];
    const clamp = (v, max) => Math.min(Math.max(v, 0), Math.max(max, 0));
    const corner = [clamp(x + to[0] - from[0], width - w), clamp(y + to[1] - from[1], height - h)];
    await change("edit", { move_image: { page, index: target.index, bounds: [corner, [w, h]] } });
    return refresh();
  }
  const { lines, runs } = await contents(page);
  const covered = runs.filter((r) => r.text.trim() && holds(bounds, middle(r.bounds)));
  const words = lines.filter((l) => covered.some((r) => holds(l.bounds, middle(r.bounds))));
  await pick({ kind: "area", page, areas: [bounds], from, to, covered: covered.map((r) => r.bounds) }, words.map((l) => l.text).join("\n"));
});

// The parts of the panel that each kind uses.
const PARTS = {
  text: ["text", "style", "write", "over", "erase"],
  area: ["text", "style", "write", "add", "over", "erase", "insert", "shapes"],
  picture: ["picture"],
  note: ["note"],
  field: ["field"],
};
const TITLES = { text: "文字", area: "囲んだ範囲", picture: "画像", note: "注釈", field: "入力欄" };

async function pick(next, text = "") {
  target = next;
  document.querySelectorAll(".picked").forEach((mark) => mark.remove());
  for (const part of document.querySelectorAll("[data-part]")) {
    part.hidden = !next || !PARTS[next.kind].includes(part.dataset.part);
  }
  $("hint").hidden = Boolean(next);
  $("target").textContent = next ? (next.paragraph ? "段落" : TITLES[next.kind]) : "編集する所を選ぶ";
  if (!next) return;
  for (const bounds of next.areas) {
    const mark = element("div", { className: "mark picked" });
    place(mark, next.page, bounds);
    pageElement(next.page).append(mark);
  }
  if (next.kind === "note") $("note-text").textContent = next.text || "コメントはありません。";
  if (next.kind === "picture") $("picture-fixed").textContent = next.fixed ? `移動できません。${next.fixed}` : "ドラッグで移動します。";
  if (next.kind === "field") return showField(next.field);
  if (next.kind !== "text" && next.kind !== "area") return;
  $("text").value = text;
  const style = await call("style", { page: next.page, bounds: next.areas[0] });
  const [, [w, h]] = next.areas[0];
  $("size").value = Math.round(style.size * 10) / 10;
  $("vertical").checked = next.kind === "text" && h > w && text.length > 1;
  const own = element("option", { value: "own", textContent: "元の色" });
  $("color").querySelector("[value=own]")?.remove();
  if (text) $("color").prepend(own);
  $("color").value = text ? "own" : "black";
  next.style = style;
  picked = JSON.stringify(styleNow());
}

const styleNow = () => ({
  font: target.style.font,
  size: Number($("size").value),
  color: COLORS[$("color").value] ?? target.style.color,
  align: $("align").value,
  vertical: $("vertical").checked,
});

function showField({ name, label, kind, value }) {
  const box = $("field-box");
  const set = (value) => apply({ set_field: { name, value } }, Object.values(value).join());
  let input;
  if (kind === "check") {
    input = element("input", { type: "checkbox", checked: Boolean(value) });
    input.onchange = () => set({ checked: input.checked });
  } else if (kind.choice) {
    input = element("select", {}, element("option", { value: "", textContent: "選択してください", disabled: true }),
      ...kind.choice.options.map((option) => element("option", { value: option, textContent: option })));
    input.value = value;
    input.onchange = () => set({ choice: input.value });
  } else {
    input = element(kind.text.multiline ? "textarea" : "input", { value });
    input.onchange = () => set({ text: input.value });
  }
  box.replaceChildren(element("label", { className: "stack" }, label || name, input));
}

const rewrite = (text, style) => ({ rewrite: { page: target.page, areas: target.areas, text, style } });

// Keep the text's own font and place where that is possible.
function written(text) {
  const { kind, page, areas, paragraph, run } = target;
  const style = styleNow();
  if (kind === "area" || JSON.stringify(style) !== picked || text.includes("\n") || style.vertical) return rewrite(text, style);
  if (paragraph) return { set_paragraph: { page, lines: areas, text } };
  return run === undefined ? rewrite(text, style) : { set_text: { page, run, text } };
}

const mark = (shape, color) => revise("注釈を付けています", "mark", {
  page: target.page, mark: shape, color, note: target.kind === "area" ? $("comment").value : "",
});

// Over the text itself. An area marks the text inside it.
function over(kind, color) {
  const areas = target.covered ?? target.areas;
  if (!areas.length) return busy("", () => { throw new Error("文字のある範囲を選択してください"); });
  return mark({ [kind]: areas }, color);
}

const draw = (shape) => apply({ draw: { page: target.page, shape, ink: { stroke: styleNow().color, fill: null, width: 1 } } });

const scale = (by) => {
  const [[x, y], [w, h]] = target.areas[0];
  const bounds = [[x + (w - w * by) / 2, y + (h - h * by) / 2], [w * by, h * by]];
  return apply({ move_image: { page: target.page, index: target.index, bounds } });
};

const arrange = (edit) => {
  const order = doc.sizes.map((_, page) => page);
  edit(order, currentPage());
  return apply({ arrange: order });
};

const actions = {
  write: () => apply(written($("text").value), $("text").value),
  add: () => apply({ add_text: { page: target.page, bounds: target.areas[0], text: $("text").value, style: styleNow() } }, $("text").value),
  erase: () => apply(rewrite("", styleNow())),
  highlight: () => over("highlight", YELLOW),
  underline: () => over("underline", RED),
  strike: () => over("strike_out", RED),
  frame: () => mark({ frame: target.areas[0] }, RED),
  arrow: () => mark({ arrow: { from: target.from, to: target.to } }, RED),
  sticky: () => mark({ note: [target.areas[0][0][0], target.areas[0][0][1] + target.areas[0][1][1]] }, YELLOW),
  rect: () => draw({ rect: target.areas[0] }),
  ellipse: () => draw({ ellipse: target.areas[0] }),
  line: () => draw({ line: { from: target.from, to: target.to } }),
  crop: () => apply({ crop: { page: target.page, bounds: target.areas[0] } }),
  seal: () => {
    const name = $("text").value.trim();
    const diameter = Math.min(200, Math.max(12, Math.min(...target.areas[0][1])));
    return apply({ seal: { page: target.page, center: middle(target.areas[0]), diameter, name } }, name);
  },
  "drop-picture": () => apply({ remove_image: { page: target.page, index: target.index } }),
  smaller: () => scale(1 / 1.1),
  larger: () => scale(1.1),
  "drop-note": () => apply({ remove_mark: { page: target.page, index: target.index } }),
  "page-left": () => apply({ rotate: { page: currentPage(), degrees: -90 } }),
  "page-right": () => apply({ rotate: { page: currentPage(), degrees: 90 } }),
  "page-up": () => arrange((order, at) => { if (at) order.splice(at - 1, 2, at, at - 1); }),
  "page-down": () => arrange((order, at) => { if (at + 1 < order.length) order.splice(at, 2, at + 1, at); }),
  "page-copy": () => arrange((order, at) => order.splice(at, 0, at)),
  "page-drop": () => arrange((order, at) => { if (order.length > 1) order.splice(at, 1); }),
  "page-blank": () => apply({ insert_blank: { at: currentPage() + 1, size: doc.sizes[currentPage()] } }),
  replace: () => apply({ replace_all: { find: $("find").value, with: $("with").value } }, $("with").value),
  header: () => margin(false),
  footer: () => margin(true),
  flatten: () => apply("flatten_form"),
  undo: () => revise("取り消しています", "undo"),
  redo: () => revise("やり直しています", "redo"),
};
const margin = (footer) => apply({ header_footer: { text: $("margin").value, footer, align: "center", size: 9, skip_first: false } }, $("margin").value);

for (const button of document.querySelectorAll("[data-edit]")) {
  button.onclick = actions[button.dataset.edit];
}
$("undo").onclick = actions.undo;
$("redo").onclick = actions.redo;

onFile($("insert-pdf"), (file) => revise("PDF を挿入しています", "insert", { at: currentPage() + 1, file }));
onFile($("insert-image"), (file) => revise("画像を入れています", "add_image", { page: target.page, bounds: target.areas[0], file }));
onFile($("replace-image"), (file) => revise("画像を差し替えています", "replace_image", { page: target.page, index: target.index, file }));

$("keep").onclick = () => busy("編集していないページが変わっていないことを確認しています", async () => {
  download(await call("save"), `${doc.stem}-編集.pdf`);
  doc.saved = doc.version;
  return "編集した PDF を保存しました。原本は変わっていません。";
});

const CHECKS = { row: "数量×単価", sum: "明細の合計", tax: "消費税", total: "税込合計", kanji: "漢数字" };

$("check").onclick = () => busy("金額を確認しています", async () => {
  const found = await call("check");
  document.querySelectorAll(".leak").forEach((mark) => mark.remove());
  doc.inspected = undefined;
  $("checks").replaceChildren();
  for (const { page, kind, bounds, found: text, expected } of found) {
    finding($("checks"), `${page + 1} ページ　${CHECKS[kind]}`, `${text} → ${expected}`, page, bounds);
  }
  const pages = [...new Set(found.map(({ page }) => page))];
  return found.length
    ? `${pagesText(pages)} ページ目に、計算の合わない金額の候補が ${found.length} 件あります。原本と照合してください。`
    : "計算の合わない金額は見つかりませんでした。すべての誤りが見つかるわけではありません。";
});
