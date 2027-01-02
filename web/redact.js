// Find what a redaction left behind, choose what to cover, and save the redacted PDF.
import { $, busy, call, download, element, pagesText, status, withFont } from "./engine.js";
import { doc, finding, pageElement, place } from "./pages.js";
import { offer } from "./ocr.js";

const KINDS = {
  covered_text: "覆われた文字",
  invisible_text: "見えない文字",
  annotation: "注釈・フォーム",
  property: "文書のプロパティ",
  attachment: "添付ファイル",
};

const GROUPS = {
  person: "氏名",
  company: "会社・団体名",
  address: "住所",
  postal_code: "郵便番号",
  phone: "電話番号",
  email: "メールアドレス",
  my_number: "マイナンバー",
  corporate_number: "法人番号",
  card: "カード番号",
  bank_account: "口座番号",
  date: "日付",
  amount: "金額",
};

// Inspect the document as it is now. Runs again only after it has changed.
export async function enter() {
  const owner = doc;
  const { version } = doc;
  countAreas();
  if (doc.inspected === version) return;
  doc.inspected = version;
  const current = () => owner === doc && version === doc.version;
  $("summary").textContent = "検査しています";
  $("summary").className = "busy";
  $("limits").textContent = "";
  document.querySelectorAll(".leak").forEach((mark) => mark.remove());
  $("checks").replaceChildren();
  $("findings").replaceChildren();
  $("cover").hidden = true;
  $("candidates").replaceChildren();
  doc.sync = [];
  try {
    const audit = await call("audit");
    if (!current()) return;
    showAudit(audit);
    const candidates = await call("candidates");
    if (current()) showCandidates(candidates);
  } catch (error) {
    if (!current()) return;
    status(error.message);
    if ($("summary").className === "busy") {
      $("summary").textContent = "検査できませんでした";
      $("summary").className = "found";
    }
  }
}

function showAudit({ findings, image_only_pages, undrawn_font_pages }) {
  offer(image_only_pages);
  $("summary").textContent = findings.length
    ? `確認が必要な項目が ${findings.length} 件あります`
    : "隠れた文字は見つかりませんでした";
  $("summary").className = findings.length ? "found" : "clear";
  $("limits").textContent = [
    image_only_pages.length && `${pagesText(image_only_pages)} ページ目は画像だけです。画像の中の文字は検査していません。`,
    undrawn_font_pages.length && `${pagesText(undrawn_font_pages)} ページ目は PDF にフォントが入っていないため、表示されない文字があります。見えない文字の検査はデスクトップ版で行ってください。`,
    doc.read && "画像から読み取った文字には、読み違いや抜けがあります。抜けがありそうな行は行全体を範囲にしますが、見分けられない行もあります。候補にない番号や氏名、選んだ範囲からはみ出した文字がないか、ページを見て確かめてください。",
    "ファイルに残る以前の版は検査していません。消し忘れがないことの証明にはなりません。公開前に目視でも確認してください。",
  ].filter(Boolean).join("");
  for (const { kind, page, bounds, text } of findings) {
    const where = page === null ? KINDS[kind] : `${page + 1} ページ　${KINDS[kind]}`;
    finding($("findings"), where, text, page, bounds);
  }
  // Invisible text is left out: on a scan with a text layer it is the whole document.
  const found = findings.filter(({ kind, bounds }) => bounds && kind === "covered_text");
  $("cover").hidden = found.length === 0;
  $("cover").textContent = `覆われた ${found.length} か所をすべて消す範囲にする`;
  $("cover").onclick = () => addAreas(found);
}

const key = ({ page, bounds }) => JSON.stringify([page, bounds]);
const areasOf = (found) => found.flatMap(({ page, areas }) => areas.map((bounds) => ({ page, bounds })));

// A box that chooses or drops all of the areas, and follows changes made on the pages.
function chooser(label, items) {
  const box = element("input", { type: "checkbox" });
  box.onchange = () => {
    if (box.checked) return addAreas(items);
    const drop = new Set(items.map(key));
    for (const area of doc.areas.filter((area) => drop.has(key(area)))) area.remove();
  };
  doc.sync.push((taken) => {
    const count = items.filter((item) => taken.has(key(item))).length;
    box.checked = count === items.length;
    box.indeterminate = count > 0 && !box.checked;
  });
  return element("label", {}, box, label);
}

function showCandidates(candidates) {
  $("candidates").replaceChildren(...Object.entries(GROUPS).flatMap(([kind, name]) => {
    const found = candidates.filter((candidate) => candidate.kind === kind);
    if (!found.length) return [];
    return [element("details", {},
      element("summary", {}, chooser(`${name}　${found.length} 件`, areasOf(found))),
      element("ul", {}, ...found.map((candidate) => element("li", {},
        chooser(candidate.text, areasOf([candidate])),
        element("small", { textContent: `${candidate.page + 1} ページ` })))))];
  }));
  if (!candidates.length) $("candidates").textContent = "自動では見つかりませんでした。";
  countAreas();
}

// Skips what is already chosen and returns how many were added.
function addAreas(items) {
  const taken = new Set(doc.areas.map(key));
  const fresh = items.filter((item) => !taken.has(key(item)));
  for (const { page, bounds } of fresh) addArea(page, bounds);
  return fresh.length;
}

function countAreas() {
  const count = doc.areas.length;
  $("count").textContent = count ? `${count} か所を選択中` : "まだ選んでいません";
  $("save").disabled = $("images").disabled = count === 0;
  const taken = new Set(doc.areas.map(key));
  for (const update of doc.sync) update(taken);
}

function addArea(page, bounds) {
  const area = { page, bounds };
  const button = element("button", { type: "button", className: "mark area" });
  button.setAttribute("aria-label", "この墨消しを外す");
  place(button, page, bounds);
  area.remove = () => {
    doc.areas.splice(doc.areas.indexOf(area), 1);
    button.remove();
    countAreas();
  };
  button.onclick = area.remove;
  doc.areas.push(area);
  pageElement(page).append(button);
  countAreas();
}

// Show the area as it will be painted: whole characters, never half of one.
export function area(page, bounds) {
  if (Math.min(...bounds[1]) < 3) return;
  const owner = doc;
  call("cover", [{ page, bounds }]).then(
    (areas) => owner === doc && addAreas(areas),
    (error) => owner === doc && status(error.message),
  );
}

$("search").onsubmit = async (event) => {
  event.preventDefault();
  const owner = doc;
  const query = $("query").value.trim();
  if (!query) return;
  try {
    const found = await call("find", query);
    if (owner !== doc) return;
    const added = addAreas(areasOf(found));
    status(added ? `「${query}」を ${found.length} か所で選びました` : "その語句は、ほかに見つかりませんでした");
  } catch (error) {
    if (owner === doc) status(error.message);
  }
};

const save = (images) => busy("墨消しした PDF を作り、検査しています", async () => {
  const { stem } = doc;
  const areas = doc.areas.map(({ page, bounds }) => ({ page, bounds }));
  const look = { fill: $("fill").value, label: $("label").value.trim() };
  const { pdf, report } = await withFont(look.label, () => call("redact", { areas, images, look }));
  download(pdf, `${stem}-墨消し.pdf`);
  return [
    `${areas.length} か所に文字と画像が残っていないことを確認して保存しました。`,
    look.label && report.labels < areas.length && `${areas.length - report.labels} か所は狭いため、文字を入れていません。`,
    report.reason && "範囲だけを安全に消せないため、全ページを画像にしました。",
    report.elsewhere.length && `注意：消した語が ${pagesText(report.elsewhere)} ページ目の別の場所に残っています。`,
    report.unseen.length && `注意：${pagesText(report.unseen)} ページ目に、見えないがコピーできる文字があります。`,
  ].filter(Boolean).join("");
});
$("fill").onchange = () => { $("pages").dataset.fill = $("fill").value; };
$("label").oninput = () => {
  $("pages").style.setProperty("--label", JSON.stringify($("label").value.trim()));
};
$("save").onclick = () => save(false);
$("images").onclick = () => save(true);
