// The open document and its pages on screen.
import { $, call, element, status } from "./engine.js";

// Replaced by each file that is opened.
export let doc;
export const setDoc = (next) => {
  for (const url of doc?.urls.values() ?? []) URL.revokeObjectURL(url);
  doc = next;
};

// What a press on a page does. Set by the chosen task: `area(page, bounds, from, to)` after a
// drag, `point(page, at, reach)` after a click, in points from the page's lower left corner.
// `reach` is how far a finger may miss.
export const pointer = { area() {}, point() {} };

// Draw a page only once it comes near the viewport.
const drawer = new IntersectionObserver((entries) => {
  for (const { isIntersecting, target } of entries) {
    if (!isIntersecting) continue;
    drawer.unobserve(target);
    const owner = doc;
    const version = doc.version;
    const page = Number(target.dataset.page);
    call("page", page).then((png) => {
      if (owner !== doc || version !== doc.version || !target.isConnected) return;
      const image = new Image();
      image.src = URL.createObjectURL(new Blob([png], { type: "image/png" }));
      image.alt = "";
      URL.revokeObjectURL(doc.urls.get(target));
      doc.urls.set(target, image.src);
      target.querySelector(":scope > img")?.remove();
      target.prepend(image);
    }, (error) => owner === doc && version === doc.version && status(error.message));
  }
}, { root: $("pages"), rootMargin: "600px" });

// Show the document as it is now. Pages that keep their size keep their old image until drawn.
export function layPages(sizes) {
  const old = [...$("pages").children];
  const same = JSON.stringify(sizes) === JSON.stringify(doc.sizes) && old.length === sizes.length;
  doc.sizes = sizes;
  doc.version += 1;
  drawer.disconnect();
  if (!same || !doc.urls.size) {
    for (const url of doc.urls.values()) URL.revokeObjectURL(url);
    doc.urls.clear();
    const top = $("pages").scrollTop;
    $("pages").replaceChildren(...sizes.map(([width, height], page) => {
      const made = element("div", { className: "page" });
      made.dataset.page = page;
      made.style.aspectRatio = `${width} / ${height}`;
      made.setAttribute("role", "group");
      made.setAttribute("aria-label", `${page + 1} ページ`);
      return made;
    }));
    $("pages").scrollTop = top;
  }
  for (const page of $("pages").children) drawer.observe(page);
}

export const pageElement = (page) => $("pages").children[page];

// The page that fills most of the view.
export function currentPage() {
  const view = $("pages").getBoundingClientRect();
  const shown = [...$("pages").children].map((page) => {
    const box = page.getBoundingClientRect();
    return Math.min(box.bottom, view.bottom) - Math.max(box.top, view.top);
  });
  return shown.indexOf(Math.max(...shown));
}

export function place(target, page, [[x, y], [w, h]]) {
  const [width, height] = doc.sizes[page];
  target.style.left = `${(x / width) * 100}%`;
  target.style.top = `${((height - y - h) / height) * 100}%`;
  target.style.width = `${(w / width) * 100}%`;
  target.style.height = `${(h / height) * 100}%`;
}

// An entry of a list of findings. One with a place on a page is marked there and leads to it.
export function finding(list, where, text, page, bounds) {
  const entry = element(bounds ? "button" : "div", {}, element("small", { textContent: where }), text);
  if (bounds) {
    const mark = element("div", { className: "mark leak" });
    place(mark, page, bounds);
    pageElement(page).append(mark);
    entry.onclick = () => {
      document.querySelector(".leak.current")?.classList.remove("current");
      document.querySelector("#panel [aria-current]")?.removeAttribute("aria-current");
      mark.classList.add("current");
      entry.setAttribute("aria-current", "true");
      mark.scrollIntoView({ block: "center" });
    };
  }
  list.append(element("li", {}, entry));
}

// A finger scrolls the page unless this is on.
export function drawing(on) {
  $("pages").classList.toggle("drawing", on);
  $("draw").setAttribute("aria-pressed", on);
  $("draw").textContent = on ? "囲むのをやめてスクロールする" : "指で囲む";
}
$("draw").onclick = () => drawing(!$("pages").classList.contains("drawing"));

const locate = (target, { clientX, clientY }) => {
  const [width, height] = doc.sizes[target.dataset.page];
  const box = target.getBoundingClientRect();
  const clamp = (v) => Math.min(1, Math.max(0, v));
  return [clamp((clientX - box.left) / box.width) * width, (1 - clamp((clientY - box.top) / box.height)) * height];
};

// Also fires for a tap of a finger that would have scrolled.
$("pages").onclick = (event) => {
  const target = event.target.closest(".page");
  if (!target || event.target.closest("button") || $("panel").inert) return;
  if (target.dataset.dragged) return delete target.dataset.dragged;
  const page = Number(target.dataset.page);
  const reach = (10 / target.getBoundingClientRect().width) * doc.sizes[page][0];
  pointer.point(page, locate(target, event), reach);
};

$("pages").onpointerdown = (event) => {
  if (event.pointerType === "touch" && !$("pages").classList.contains("drawing")) return;
  const target = event.target.closest(".page");
  if (!target || event.button !== 0 || event.target.closest("button") || $("panel").inert) return;
  const page = Number(target.dataset.page);
  const from = locate(target, event);
  const draft = element("div", { className: "mark draft" });
  let to, bounds;
  delete target.dataset.dragged;
  target.setPointerCapture(event.pointerId);
  target.onpointermove = (move) => {
    to = locate(target, move);
    bounds = [[Math.min(from[0], to[0]), Math.min(from[1], to[1])], [Math.abs(to[0] - from[0]), Math.abs(to[1] - from[1])]];
    place(draft, page, bounds);
    target.append(draft);
  };
  const finish = (keep) => {
    target.onpointermove = target.onpointerup = target.onpointercancel = null;
    draft.remove();
    if (!keep || !bounds || Math.max(...bounds[1]) < 3) return;
    target.dataset.dragged = true;
    pointer.area(page, bounds, from, to);
  };
  target.onpointerup = () => finish(true);
  target.onpointercancel = () => finish(false);
};
