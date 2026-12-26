// Runs a suite in a module Web Worker, where an editor renders off the
// main thread, and posts the outcome back to the page.

import { run } from "./harness.mjs";

const params = new URL(self.location.href).searchParams;
const suite = params.get("suite");
const moduleName = params.get("module") ?? "full";
run(suite, moduleName).then(
  (result) => self.postMessage({ result }),
  (error) => self.postMessage({ error: String(error?.stack ?? error) }),
);
