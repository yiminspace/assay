import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

/**
 * Registered browser storage keys used by the Assay SPA.
 * Every `as_*` key must be explicitly registered here (aligned with Loom/Quarry invariants).
 */
export const ALLOWED_STORAGE_KEYS = new Set([
  "as_lang",
  "as_tab",
  "as_diff_mode",
  "as_viewed_files",
]);

const NAMED_CSS_COLORS = new Set([
  "aliceblue", "antiquewhite", "aqua", "aquamarine", "azure", "beige", "bisque",
  "black", "blanchedalmond", "blue", "blueviolet", "brown", "burlywood",
  "cadetblue", "chartreuse", "chocolate", "coral", "cornflowerblue", "cornsilk",
  "crimson", "cyan", "darkblue", "darkcyan", "darkgoldenrod", "darkgray",
  "darkgreen", "darkgrey", "darkkhaki", "darkmagenta", "darkolivegreen",
  "darkorange", "darkorchid", "darkred", "darksalmon", "darkseagreen",
  "darkslateblue", "darkslategray", "darkslategrey", "darkturquoise",
  "darkviolet", "deeppink", "deepskyblue", "dimgray", "dimgrey", "dodgerblue",
  "firebrick", "floralwhite", "forestgreen", "fuchsia", "gainsboro",
  "ghostwhite", "gold", "goldenrod", "gray", "green", "greenyellow", "grey",
  "honeydew", "hotpink", "indianred", "indigo", "ivory", "khaki", "lavender",
  "lavenderblush", "lawngreen", "lemonchiffon", "lightblue", "lightcoral",
  "lightcyan", "lightgoldenrodyellow", "lightgray", "lightgreen", "lightgrey",
  "lightpink", "lightsalmon", "lightseagreen", "lightskyblue", "lightslategray",
  "lightslategrey", "lightsteelblue", "lightyellow", "lime", "limegreen",
  "linen", "magenta", "maroon", "mediumaquamarine", "mediumblue",
  "mediumorchid", "mediumpurple", "mediumseagreen", "mediumslateblue",
  "mediumspringgreen", "mediumturquoise", "mediumvioletred", "midnightblue",
  "mintcream", "mistyrose", "moccasin", "navajowhite", "navy", "oldlace",
  "olive", "olivedrab", "orange", "orangered", "orchid", "palegoldenrod",
  "palegreen", "paleturquoise", "palevioletred", "papayawhip", "peachpuff",
  "peru", "pink", "plum", "powderblue", "purple", "rebeccapurple", "red",
  "rosybrown", "royalblue", "saddlebrown", "salmon", "sandybrown", "seagreen",
  "seashell", "sienna", "silver", "skyblue", "slateblue", "slategray",
  "slategrey", "snow", "springgreen", "steelblue", "tan", "teal", "thistle",
  "tomato", "turquoise", "violet", "wheat", "white", "whitesmoke", "yellow",
  "yellowgreen",
]);

const COLOR_FUNC_RE = /\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch)\s*\(/i;
const HEX_COLOR_RE = /#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})\b/;
const CSS_COLOR_DECL_RE = /^\s*(?:--[\w-]+|color|background(?:-color)?|border(?:-(?:top|right|bottom|left))?(?:-color)?|outline(?:-color)?|fill|stroke|caret-color|accent-color|text-decoration-color|box-shadow|text-shadow)\s*:\s*([^;{}]+)/i;
const JSX_COLOR_STYLE_RE = /\b(?:color|background|backgroundColor|borderColor|borderTopColor|borderRightColor|borderBottomColor|borderLeftColor|outlineColor|fill|stroke)\s*[:=]\s*["'`]([^"'`]+)["'`]/g;
const CSS_VAR_DECL_RE = /(--[a-zA-Z0-9_-]+)\s*:/g;
const TS_CSS_VAR_SET_RE = /(?:\bsetProperty\s*\(\s*["'`](--[a-zA-Z0-9_-]+)["'`]\s*,|["'`](--[a-zA-Z0-9_-]+)["'`]\s*:)/g;
const CSS_VAR_REF_RE = /var\(\s*(--[a-zA-Z0-9_-]+)\s*([,)])/g;

function lineNumberAt(source, index) {
  let line = 1;
  for (let i = 0; i < index; i += 1) {
    if (source.charCodeAt(i) === 10) line += 1;
  }
  return line;
}

export function stripComments(source, isCss) {
  let out = "";
  let i = 0;
  let quote = null;
  while (i < source.length) {
    const ch = source[i];
    const next = source[i + 1];
    if (quote) {
      out += ch;
      if (ch === "\\" && i + 1 < source.length) {
        out += next;
        i += 2;
        continue;
      }
      if (ch === quote) quote = null;
      i += 1;
      continue;
    }
    if (ch === "/" && next === "*") {
      i += 2;
      while (i < source.length && !(source[i] === "*" && source[i + 1] === "/")) {
        out += source[i] === "\n" ? "\n" : " ";
        i += 1;
      }
      i += 2;
      continue;
    }
    if (!isCss && ch === "/" && next === "/") {
      while (i < source.length && source[i] !== "\n") {
        out += " ";
        i += 1;
      }
      continue;
    }
    if (ch === '"' || ch === "'" || (!isCss && ch === "`")) {
      quote = ch;
    }
    out += ch;
    i += 1;
  }
  return out;
}

function findNamedColorsInValue(value) {
  const withoutVars = value.replace(/var\([^)]*\)/g, " ").replace(/color-mix\(/gi, " ");
  const tokens = withoutVars.match(/\b[a-z]+\b/gi) ?? [];
  return tokens.filter((tok) => NAMED_CSS_COLORS.has(tok.toLowerCase()));
}

export function checkDesignTokens(source, filename) {
  const isCss = filename.endsWith(".css");
  const stripped = stripComments(source, isCss);
  const lines = stripped.split("\n");
  const errors = [];

  for (let idx = 0; idx < lines.length; idx += 1) {
    const line = lines[idx];
    const lineNo = idx + 1;

    if (COLOR_FUNC_RE.test(line)) {
      errors.push(`${filename}:${lineNo}: literal color function forbidden (use Voyage CSS design tokens)`);
    }

    if (isCss) {
      for (const segment of line.split(/[;{}]/)) {
        const trimmed = segment.trim();
        if (!trimmed) continue;
        const colon = trimmed.indexOf(":");
        if (colon === -1) continue;
        const prop = trimmed.slice(0, colon).trim();
        if (!/^-?[a-z][\w-]*$/i.test(prop)) continue;
        const val = trimmed.slice(colon + 1);
        if (HEX_COLOR_RE.test(val)) {
          errors.push(`${filename}:${lineNo}: literal hex color forbidden in CSS declaration '${prop}'`);
        }
        if (CSS_COLOR_DECL_RE.test(`${prop}:${val}`)) {
          for (const named of findNamedColorsInValue(val)) {
            errors.push(`${filename}:${lineNo}: literal named color '${named}' forbidden in '${prop}'`);
          }
        }
      }
    } else {
      JSX_COLOR_STYLE_RE.lastIndex = 0;
      let match;
      while ((match = JSX_COLOR_STYLE_RE.exec(line)) !== null) {
        const val = match[1];
        if (HEX_COLOR_RE.test(val)) {
          errors.push(`${filename}:${lineNo}: literal hex color '${val}' forbidden in component style`);
        }
        for (const named of findNamedColorsInValue(val)) {
          errors.push(`${filename}:${lineNo}: literal named color '${named}' forbidden in component style`);
        }
      }
    }
  }
  return errors;
}

export function checkStorageKeys(source, filename) {
  const isCss = filename.endsWith(".css");
  const stripped = stripComments(source, isCss);
  const lines = stripped.split("\n");
  const errors = [];
  const keyRe = /["'`](as_[a-zA-Z0-9_:-]+)["'`]/g;

  for (let idx = 0; idx < lines.length; idx += 1) {
    const line = lines[idx];
    const lineNo = idx + 1;
    keyRe.lastIndex = 0;
    let match;
    while ((match = keyRe.exec(line)) !== null) {
      const key = match[1];
      if (!ALLOWED_STORAGE_KEYS.has(key)) {
        errors.push(`${filename}:${lineNo}: unregistered storage key '${key}'`);
      }
    }
  }
  return errors;
}

function walkSourceFiles(dir) {
  if (!fs.existsSync(dir)) return [];
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...walkSourceFiles(full));
    } else if (/\.(css|ts|tsx)$/.test(entry.name) && !/\.test\./.test(entry.name)) {
      out.push(full);
    }
  }
  return out.sort();
}

function extractDeclaredCssVars(source, isCss) {
  const stripped = stripComments(source, isCss);
  const vars = new Set();
  const re = isCss ? CSS_VAR_DECL_RE : TS_CSS_VAR_SET_RE;
  re.lastIndex = 0;
  let match;
  while ((match = re.exec(stripped)) !== null) {
    const varName = match[1] ?? match[2];
    if (varName) vars.add(varName);
  }
  return vars;
}

export function collectDeclaredCssVars(srcDir) {
  const declared = new Set();
  const webDir = path.dirname(srcDir);
  const scriptWebDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
  const candidateVoyageDirs = [
    path.join(webDir, "node_modules/@yiminlab/voyage"),
    path.join(scriptWebDir, "node_modules/@yiminlab/voyage"),
  ];
  let voyageLoaded = false;
  for (const voyageDir of candidateVoyageDirs) {
    const cssFiles = ["tokens.css", "voyage.css"]
      .map((name) => path.join(voyageDir, name))
      .filter((p) => fs.existsSync(p));
    if (cssFiles.length > 0) {
      for (const cssPath of cssFiles) {
        const css = fs.readFileSync(cssPath, "utf8");
        for (const v of extractDeclaredCssVars(css, true)) {
          declared.add(v);
        }
      }
      voyageLoaded = true;
      break;
    }
  }
  for (const file of walkSourceFiles(srcDir)) {
    const source = fs.readFileSync(file, "utf8");
    for (const v of extractDeclaredCssVars(source, file.endsWith(".css"))) {
      declared.add(v);
    }
  }
  return { declared, voyageLoaded };
}

export function checkCssCustomProperties(source, filename, declaredVars) {
  const isCss = filename.endsWith(".css");
  const stripped = stripComments(source, isCss);
  const errors = [];

  CSS_VAR_REF_RE.lastIndex = 0;
  let match;
  while ((match = CSS_VAR_REF_RE.exec(stripped)) !== null) {
    const varName = match[1];
    const delimiter = match[2];
    if (delimiter === ")" && !declaredVars.has(varName)) {
      const lineNo = lineNumberAt(stripped, match.index);
      errors.push(
        `${filename}:${lineNo}: undefined CSS custom property '${varName}' without fallback (declare in CSS or use a Voyage token)`,
      );
    }
  }
  return errors;
}

export function runAll(srcDir) {
  const errors = [];
  const { declared, voyageLoaded } = collectDeclaredCssVars(srcDir);
  if (!voyageLoaded) {
    errors.push(
      "node_modules/@yiminlab/voyage/{tokens,voyage}.css not found; run npm install before checking CSS variables",
    );
  }
  for (const file of walkSourceFiles(srcDir)) {
    const rel = path.relative(path.dirname(srcDir), file);
    const source = fs.readFileSync(file, "utf8");
    errors.push(...checkDesignTokens(source, rel));
    if (voyageLoaded) {
      errors.push(...checkCssCustomProperties(source, rel, declared));
    }
    errors.push(...checkStorageKeys(source, rel));
  }
  return errors;
}

const isMain = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const srcDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../src");
  const errors = runAll(srcDir);
  if (errors.length > 0) {
    console.error("Frontend invariant violations:\n" + errors.map((e) => `  - ${e}`).join("\n"));
    process.exit(1);
  }
}
