// Browser test fixture for the Monaco binding (Vite build only).
import * as monaco from "monaco-editor";

import { createChecker, RltError } from "../../../dist/index.js";
import { attachChecker } from "../../../dist/monaco/index.js";

const editor = monaco.editor.create(document.querySelector("#editor"), { value: "", language: "plaintext" });
globalThis.rlt = { createChecker, RltError, attachChecker, monaco, editor };
globalThis.rltReady = true;
