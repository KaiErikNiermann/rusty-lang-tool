// Browser test fixture: exposes the built package (dist/) to the tests, the way an app bundles it.
import { createChecker, RltError } from "../../../dist/index.js";

globalThis.rlt = { createChecker, RltError };
globalThis.rltReady = true;
