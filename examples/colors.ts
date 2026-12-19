// Open this file in Zed: every color below should get a swatch.
// Click a swatch and press Ctrl+Space for the palette, Ctrl+. to convert.

export const theme = {
  primary: "#1e90ff",
  accent: '#f0a',
  overlay: "#00000080",
  border: `1px solid rgb(34, 139, 34)`,
  shadow: "0 2px 4px rgba(0, 0, 0, 0.25)",
};

export const BRAND = 0x5865f2; // numeric colors too; brand teal is #008080

class Counter {
  #add = 1; // private field: not a color
  issue = "see #1234"; // short all-digit: an issue number, not a color
}
