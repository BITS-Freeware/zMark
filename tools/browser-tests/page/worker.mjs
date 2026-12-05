// Runs a suite in a module Web Worker, where an editor renders off the
// main thread, and posts the outcome back to the page.

import { run } from "./harness.mjs";

const suite = new URL(self.location.href).searchParams.get("suite");
run(suite).then(
  (result) => self.postMessage({ result }),
  (error) => self.postMessage({ error: String(error?.stack ?? error) }),
);
