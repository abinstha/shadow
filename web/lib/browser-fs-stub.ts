// Browser stand-in for Node's `fs`. @anchor-lang/core's browser bundle has a
// `require("fs")` inside NodeWallet.local(), which this app never calls.
// If anything does call it, it fails loudly instead of returning fake data.
export function readFileSync(): never {
  throw new Error("fs.readFileSync is not available in the browser (Anchor NodeWallet is Node-only)");
}
const fs = { readFileSync };
export default fs;
