const $ = (id) => document.getElementById(id);
const LIMIT = 50 * 1024 * 1024;
const KINDS = {
  covered_text: "覆われた文字",
  invisible_text: "見えない文字",
  annotation: "注釈・フォーム",
  property: "文書のプロパティ",
  attachment: "添付ファイル",
};

let worker;
let calls = new Map();
let next = 0;

function call(command, argument, transfer = []) {
  worker ??= start();
  return new Promise((resolve, reject) => {
    calls.set(++next, { resolve, reject });
    worker.postMessage({ id: next, command, argument }, transfer);
  });
}

function start() {
  const created = new Worker("worker.js", { type: "module" });
  const stop = (message) => {
    created.terminate();
    if (worker === created) worker = undefined;
    for (const { reject } of calls.values()) reject(new Error(message));
    calls.clear();
  };
  created.onmessage = ({ data }) => {
    const waiting = calls.get(data.id);
    calls.delete(data.id);
    if (data.error) waiting.reject(new Error(data.error));
    else waiting.resolve(data.result);
    if (data.fatal) stop(data.error);
  };
  created.onerror = () => stop("PDF エンジンを読み込めません");
  return created;
}

// The open document. `opening` guards against results of a file replaced meanwhile.
let doc;
let opening = 0;

const status = (message = "") => { $("status").textContent = message; };

async function open(file) {
  const turn = ++opening;
  if (file.size > LIMIT) return status("50 MiB 以下の PDF を選択してください");
  status("読み込んでいます");
  try {
    const bytes = new Uint8Array(await file.arrayBuffer());
    const { sizes, lines } = await call("open", bytes, [bytes.buffer]);
    if (turn !== opening) return;
    for (const url of doc?.urls ?? []) URL.revokeObjectURL(url);
    doc = { name: file.name, sizes, lines, areas: [], urls: [] };
    $("name").textContent = file.name;
    $("welcome").hidden = true;
    $("open").hidden = $("pages").hidden = $("panel").hidden = false;
    $("panel").scrollTop = 0;
    draw(false);
    $("summary").textContent = "検査しています";
    $("summary").className = "busy";
    $("limits").textContent = "";
    $("findings").replaceChildren();
    $("cover").hidden = true;
    layPages();
    countAreas();
    status();
    const audit = await call("audit");
    if (turn !== opening) return;
    showAudit(audit);
    status();
  } catch (error) {
    if (turn !== opening) return;
    status(error.message);
    if ($("summary").className === "busy") {
      $("summary").textContent = "検査できませんでした";
      $("summary").className = "found";
    }
  }
}

// Draw a page only once it comes near the viewport.
const drawer = new IntersectionObserver((entries) => {
  for (const { isIntersecting, target } of entries) {
    if (!isIntersecting) continue;
    drawer.unobserve(target);
    const owner = doc;
    call("page", Number(target.dataset.page)).then((png) => {
      if (owner !== doc) return;
      const url = URL.createObjectURL(new Blob([png], { type: "image/png" }));
      doc.urls.push(url);
      const image = new Image();
      image.src = url;
      image.alt = "";
      target.prepend(image);
    }, (error) => owner === doc && status(error.message));
  }
}, { root: $("pages"), rootMargin: "600px" });

function layPages() {
  drawer.disconnect();
  $("pages").replaceChildren(...doc.sizes.map(([width, height], page) => {
    const element = document.createElement("div");
    element.className = "page";
    element.dataset.page = page;
    element.style.aspectRatio = `${width} / ${height}`;
    element.setAttribute("role", "group");
    element.setAttribute("aria-label", `${page + 1} ページ`);
    drawer.observe(element);
    return element;
  }));
  $("pages").scrollTop = 0;
}

function place(element, page, [[x, y], [w, h]]) {
  const [width, height] = doc.sizes[page];
  element.style.left = `${(x / width) * 100}%`;
  element.style.top = `${((height - y - h) / height) * 100}%`;
  element.style.width = `${(w / width) * 100}%`;
  element.style.height = `${(h / height) * 100}%`;
}

function showAudit({ findings, image_only_pages, undrawn_font_pages }) {
  $("summary").textContent = findings.length
    ? `確認が必要な項目が ${findings.length} 件あります`
    : "隠れた文字は見つかりませんでした";
  $("summary").className = findings.length ? "found" : "clear";
  const list = (pages) => pages.map((page) => page + 1).join("、");
  $("limits").textContent = [
    image_only_pages.length && `${list(image_only_pages)} ページ目は画像だけです。画像の中の文字は検査していません。`,
    undrawn_font_pages.length && `${list(undrawn_font_pages)} ページ目は PDF にフォントが入っていないため、表示されない文字があります。見えない文字の検査はデスクトップ版で行ってください。`,
    "ファイルに残る以前の版は検査していません。消し忘れがないことの証明にはなりません。公開前に目視でも確認してください。",
  ].filter(Boolean).join("");
  $("findings").replaceChildren(...findings.map(({ kind, page, bounds, text }) => {
    const entry = document.createElement(bounds ? "button" : "div");
    const where = document.createElement("small");
    where.textContent = page === null ? KINDS[kind] : `${page + 1} ページ　${KINDS[kind]}`;
    entry.append(where, text);
    if (bounds) {
      const mark = document.createElement("div");
      mark.className = "mark leak";
      place(mark, page, bounds);
      $("pages").children[page].append(mark);
      entry.onclick = () => {
        document.querySelector(".leak.current")?.classList.remove("current");
        $("findings").querySelector("[aria-current]")?.removeAttribute("aria-current");
        mark.classList.add("current");
        entry.setAttribute("aria-current", "true");
        mark.scrollIntoView({ block: "center" });
      };
    }
    const item = document.createElement("li");
    item.append(entry);
    return item;
  }));
  // Invisible text is left out: on a scan with a text layer it is the whole document.
  const found = findings.filter(({ kind, bounds }) => bounds && kind === "covered_text");
  $("cover").hidden = found.length === 0;
  $("cover").textContent = `覆われた ${found.length} か所をすべて消す範囲にする`;
  $("cover").onclick = () => addAreas(found);
}

// Skips what is already chosen and returns how many were added.
function addAreas(items) {
  const key = ({ page, bounds }) => JSON.stringify([page, bounds]);
  const taken = new Set(doc.areas.map(key));
  const fresh = items.filter((item) => !taken.has(key(item)));
  for (const { page, bounds } of fresh) addArea(page, bounds);
  return fresh.length;
}

function countAreas() {
  const count = doc.areas.length;
  $("count").textContent = count ? `${count} か所を選択中` : "まだ選んでいません";
  $("save").disabled = count === 0;
}

function addArea(page, bounds) {
  const area = { page, bounds };
  const button = document.createElement("button");
  button.type = "button";
  button.className = "mark area";
  button.setAttribute("aria-label", "この墨消しを外す");
  place(button, page, bounds);
  button.onclick = () => {
    doc.areas.splice(doc.areas.indexOf(area), 1);
    button.remove();
    countAreas();
  };
  doc.areas.push(area);
  $("pages").children[page].append(button);
  countAreas();
}

// A finger scrolls the page unless this is on.
function draw(on) {
  $("pages").classList.toggle("drawing", on);
  $("draw").setAttribute("aria-pressed", on);
  $("draw").textContent = on ? "囲むのをやめてスクロールする" : "指で囲む";
}
$("draw").onclick = () => draw(!$("pages").classList.contains("drawing"));

$("pages").onpointerdown = (event) => {
  if (event.pointerType === "touch" && !$("pages").classList.contains("drawing")) return;
  const target = event.target.closest(".page");
  if (!target || event.button !== 0 || event.target.closest(".area")) return;
  const page = Number(target.dataset.page);
  const [width, height] = doc.sizes[page];
  const at = ({ clientX, clientY }) => {
    const box = target.getBoundingClientRect();
    const clamp = (v) => Math.min(1, Math.max(0, v));
    return [clamp((clientX - box.left) / box.width) * width, (1 - clamp((clientY - box.top) / box.height)) * height];
  };
  const [x0, y0] = at(event);
  const draft = document.createElement("div");
  draft.className = "mark area";
  let bounds;
  target.setPointerCapture(event.pointerId);
  target.onpointermove = (move) => {
    const [x1, y1] = at(move);
    bounds = [[Math.min(x0, x1), Math.min(y0, y1)], [Math.abs(x1 - x0), Math.abs(y1 - y0)]];
    place(draft, page, bounds);
    target.append(draft);
  };
  const finish = (keep) => {
    target.onpointermove = target.onpointerup = target.onpointercancel = null;
    draft.remove();
    if (keep && bounds && bounds[1][0] >= 3 && bounds[1][1] >= 3) addArea(page, bounds);
  };
  target.onpointerup = () => finish(true);
  target.onpointercancel = () => finish(false);
};

$("search").onsubmit = (event) => {
  event.preventDefault();
  const query = $("query").value.trim().normalize("NFKC").toLowerCase();
  if (!query) return;
  const added = addAreas(doc.lines.flatMap((lines, page) => lines
    .filter(({ text }) => text.normalize("NFKC").toLowerCase().includes(query))
    .map(({ bounds }) => ({ page, bounds }))));
  status(added ? `${added} 行を選びました` : "その語句を含む行は、ほかに見つかりませんでした");
};

$("save").onclick = async () => {
  const { name, areas } = doc;
  $("save").disabled = true;
  status("墨消しした PDF を作り、検査しています");
  try {
    const pdf = await call("redact", areas);
    const link = document.createElement("a");
    link.href = URL.createObjectURL(new Blob([pdf], { type: "application/pdf" }));
    link.download = `${name.replace(/\.pdf$/i, "")}-墨消し.pdf`;
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 60_000);
    status(`${areas.length} か所が黒く塗られ、文字と注釈がないことを確認して保存しました`);
  } catch (error) {
    status(error.message);
  }
  countAreas();
};

for (const input of document.querySelectorAll("input[type=file]")) {
  input.onchange = () => {
    if (input.files[0]) open(input.files[0]);
    input.value = "";
  };
}
ondragover = (event) => {
  event.preventDefault();
  document.body.classList.add("dropping");
};
ondragleave = (event) => {
  if (!event.relatedTarget) document.body.classList.remove("dropping");
};
ondrop = (event) => {
  event.preventDefault();
  document.body.classList.remove("dropping");
  const file = event.dataTransfer.files[0];
  if (file) open(file);
};
