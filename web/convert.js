// Export to other formats, and compare with another PDF.
import { $, busy, call, download, element, onFile } from "./engine.js";
import { doc, pageElement } from "./pages.js";

export function enter() {
  if (doc.compared !== doc.version) $("changes").replaceChildren();
}

const TYPES = {
  docx: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  xlsx: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  md: "text/markdown",
};
for (const button of document.querySelectorAll("[data-export]")) {
  const format = button.dataset.export;
  button.onclick = () => busy("書き出しています", async () => {
    download(await call("export", format), `${doc.stem}.${format}`, TYPES[format]);
    return "書き出しました。文字と表の位置が原本と異なる場合があります。";
  });
}

onFile($("compare"), (file, name) => busy("2 つの PDF を比べています", async () => {
  const changes = await call("compare", file);
  doc.compared = doc.version;
  $("changes").replaceChildren(...changes.map((change) => entry(change, name)));
  return changes.length
    ? `違いのあるページが ${changes.length} 件あります。画像の中の文字は比べていません。`
    : "ページの表示と本文に違いはありません。";
}));

function kind({ before, after, removed, added }) {
  if (before === null) return "ページ追加";
  if (after === null) return "ページ削除";
  return removed.length || added.length ? "本文の変更" : "表示の変更";
}

function entry(change, name) {
  const { before, after } = change;
  const number = (page) => (page === null ? "なし" : `${page + 1} ページ`);
  const lines = (texts, className) => texts.map((text) => element("p", { className }, text));
  const side = (title, command, page) => {
    const figure = element("figure", {}, element("figcaption", {}, `${title}　${number(page)}`));
    if (page !== null) call(command, page).then((png) => {
      const image = element("img", { alt: "", src: URL.createObjectURL(new Blob([png], { type: "image/png" })) });
      image.onload = () => URL.revokeObjectURL(image.src);
      figure.append(image);
    }, () => figure.append("表示できません"));
    return figure;
  };
  const made = element("details", {},
    element("summary", {}, `${number(before)} → ${number(after)}　${kind(change)}`),
    ...lines(change.removed, "removed"), ...lines(change.added, "added"));
  // Draw both pages when the entry is opened for the first time.
  made.addEventListener("toggle", () => {
    made.append(element("div", { className: "sides" }, side("開いている PDF", "page", before), side(name, "compared", after)));
  }, { once: true });
  made.addEventListener("toggle", () => {
    if (made.open && before !== null) pageElement(before)?.scrollIntoView({ block: "start" });
  });
  return made;
}
