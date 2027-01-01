import { $, onFile, openFile, status, useFont } from "./engine.js";
import { doc, drawing, layPages, pointer, setDoc } from "./pages.js";
import * as convert from "./convert.js";
import * as edit from "./edit.js";
import * as ocr from "./ocr.js";
import * as redact from "./redact.js";

const LIMIT = 50 * 1024 * 1024;
const tasks = { redact, edit, convert };
// `opening` guards against results of a file replaced meanwhile.
let opening = 0;

function choose(name) {
  for (const tab of document.querySelectorAll("[data-task]")) {
    const on = tab.dataset.task === name;
    if (!on && !$(tab.dataset.task).hidden) tasks[tab.dataset.task].leave?.();
    tab.setAttribute("aria-selected", on);
    tab.tabIndex = on ? 0 : -1;
    $(tab.dataset.task).hidden = !on;
  }
  pointer.area = tasks[name].area ?? (() => {});
  pointer.point = tasks[name].point ?? (() => {});
  $("pages").dataset.task = name;
  $("draw").hidden = !tasks[name].area;
  drawing(false);
  status();
  tasks[name].enter();
}
const tabs = [...document.querySelectorAll("[data-task]")];
for (const [at, tab] of tabs.entries()) {
  tab.onclick = () => choose(tab.dataset.task);
  tab.onkeydown = ({ key }) => {
    const step = { ArrowLeft: -1, ArrowRight: 1 }[key];
    if (!step) return;
    const next = tabs[(at + step + tabs.length) % tabs.length];
    next.focus();
    choose(next.dataset.task);
  };
}

async function open(file) {
  await ocr.stop();
  if (edit.unsaved() && !confirm("保存していない編集があります。別の PDF を開きますか？")) return;
  const turn = ++opening;
  if (file.size > LIMIT) return status("50 MiB 以下の PDF を選択してください");
  status("読み込んでいます");
  try {
    const state = await openFile(new Uint8Array(await file.arrayBuffer()));
    if (turn !== opening) return;
    if (doc) edit.leave();
    setDoc({
      stem: file.name.replace(/\.pdf$/i, ""),
      state,
      version: 0,
      areas: [],
      sync: [],
      urls: new Map(),
      contents: new Map(),
    });
    $("name").textContent = file.name;
    $("welcome").hidden = true;
    $("open").hidden = $("pages").hidden = $("panel").hidden = false;
    $("panel").scrollTop = $("pages").scrollTop = 0;
    $("checks").replaceChildren();
    $("ocr").hidden = true;
    layPages(state.sizes);
    choose("redact");
  } catch (error) {
    if (turn === opening) status(error.message);
  }
}

onFile($("font-file"), async (bytes) => {
  try {
    await useFont(bytes);
    $("font").hidden = true;
    status("フォントを読み込みました。もう一度操作してください");
  } catch (error) {
    status(error.message);
  }
});
for (const input of document.querySelectorAll("input[data-open]")) {
  input.onchange = () => {
    if (input.files[0]) open(input.files[0]);
    input.value = "";
  };
}
onbeforeunload = (event) => { if (edit.unsaved()) event.preventDefault(); };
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
