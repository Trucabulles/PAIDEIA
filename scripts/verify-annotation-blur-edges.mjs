import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import ts from "typescript";

const rasterSource = readFileSync(new URL("../src/components/authoring/image-annotation/nativeRasterize.ts", import.meta.url), "utf8");
const syntax = ts.createSourceFile("nativeRasterize.ts", rasterSource, ts.ScriptTarget.Latest, true);
const functionNode = syntax.statements.find((statement) => ts.isFunctionDeclaration(statement) && statement.name?.text === "drawPaddedImageSource");
assert.ok(functionNode);
const executable = ts.transpileModule(`${functionNode.getText(syntax)}\nexports.drawPaddedImageSource=drawPaddedImageSource;`, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 }
}).outputText;
const scope = vm.createContext({ exports: {} });
vm.runInContext(executable, scope);

for (const [width, height, padding] of [[100, 100, 20], [40, 20, 150]]) {
  const operations = [];
  const bounds = [];
  let tx = 0, ty = 0, sx = 1, sy = 1;
  const context = {
    save() {}, restore() { tx = 0; ty = 0; sx = 1; sy = 1; },
    translate(x, y) { tx = x; ty = y; operations.push(["translate", x, y]); },
    scale(x, y) { sx = x; sy = y; operations.push(["scale", x, y]); },
    drawImage() { bounds.push([Math.min(tx, tx + sx * width), Math.max(tx, tx + sx * width), Math.min(ty, ty + sy * height), Math.max(ty, ty + sy * height)]); }
  };
  scope.exports.drawPaddedImageSource(context, { naturalWidth: width, naturalHeight: height }, width, height, padding);
  const translations = operations.filter(([kind]) => kind === "translate");
  assert.ok(translations.some(([, x, y]) => x === padding && y === padding), "central image remains present");
  assert.ok(bounds.some(([left]) => left <= 0), "left edge is covered");
  assert.ok(bounds.some(([, right]) => right >= width + padding * 2), "right edge is covered");
  assert.ok(bounds.some(([, , top]) => top <= 0), "top edge is covered");
  assert.ok(bounds.some(([, , , bottom]) => bottom >= height + padding * 2), "bottom edge is covered");
  assert.ok(operations.some(([kind, x, y]) => kind === "scale" && x === -1 && y === -1), "corners are reflected in both axes");
}
console.log("Annotation blur: reflected image coverage includes all edges and corners, including narrow images.");
