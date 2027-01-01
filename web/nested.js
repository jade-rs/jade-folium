// Tells the page whether a worker here may start workers of its own, which threads need.
if (self.name === "inner") postMessage(true);
else {
  const inner = new Worker(import.meta.url, { type: "module", name: "inner" });
  inner.onmessage = () => postMessage(true);
  inner.onerror = () => postMessage(false);
}
