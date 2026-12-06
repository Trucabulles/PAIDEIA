import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import { Window } from "happy-dom";

const rust = readFileSync(new URL("../src-tauri/src/commands.rs", import.meta.url), "utf8");
const scormScript = rust.match(/<script>(\(function\(\)\{\{var root=document\.currentScript\.closest\('article\.find-elements-scorm'\)[\s\S]*?)<\/script>/)?.[1];
assert.ok(scormScript, "The current Find Elements SCORM script must be present");
const javascript = scormScript.replace(/__[A-Z0-9_]+__/g, '""').replaceAll("{{", "{").replaceAll("}}", "}");

const window = new Window({ url: "http://localhost/" });
const { document } = window;
document.body.innerHTML = `<article class="find-elements-scorm" data-find-elements='{"zones":[{"id":"one","shape":"rectangle","x":0,"y":0,"width":40,"height":40},{"id":"two","shape":"rectangle","x":60,"y":60,"width":40,"height":40}],"maxAttempts":2,"successThreshold":80}'>
  <div class="find-elements-intro"><span data-find-attempt-count></span><button data-find-start type="button"></button></div>
  <div class="find-elements-shade"></div>
  <div class="find-elements-stage"></div>
  <div data-find-review-host></div>
  <div data-find-actions><span data-find-attempt></span><button data-find-validate type="button"></button></div>
  <script id="find-elements-script"></script>
</article>`;
const stage = document.querySelector(".find-elements-stage");
stage.getBoundingClientRect = () => ({ left: 0, top: 0, width: 100, height: 100 });
Object.defineProperty(document, "currentScript", { configurable: true, value: document.querySelector("#find-elements-script") });
vm.runInNewContext(javascript, { document, window, CustomEvent: window.CustomEvent, ResizeObserver: window.ResizeObserver });

document.querySelector("[data-find-start]").click();
for (let index = 0; index < 5; index += 1) {
  stage.dispatchEvent(new window.MouseEvent("click", { bubbles: true, clientX: 20 + index, clientY: 20 + index }));
}
assert.equal(stage.querySelectorAll("[data-find-marker-id]").length, 2, "SCORM must stop at the number of authored zones");
console.log("Find Elements SCORM: point count stays within the authored zone count.");
window.happyDOM.abort();
