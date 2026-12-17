const RTL_CHAR_RE = /[\u0590-\u05FF\u0600-\u06FF\u0750-\u077F\u0870-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFC]/;
const RTL_STRONG_RE = /[\u0590-\u05FF\u0600-\u06FF\u0750-\u077F\u0870-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFC]/;
const LETTER_RE = /\p{L}/u;
const LRC_TIMESTAMP_RE = /\[\d{1,2}:\d{2}(?:[.:]\d{1,3})?\]/g;
const LEADING_TAG_RE = /^\s*(?:\[[^\]]*\]|\([^)]*\))\s*/;

const isRtlLanguageCode = (lang) => /^(ar|fa|per|fas|prs|pes|he|iw|ur|ps|ckb|sd|ug|yi)\b/i.test(String(lang || '').trim());

function stripNonRtlLeadingTags(str) {
  let cur = str;
  while (true) {
    const m = cur.match(LEADING_TAG_RE);
    if (!m) break;
    if (RTL_CHAR_RE.test(m[0])) break;
    const rest = cur.slice(m[0].length);
    if (!LETTER_RE.test(rest) && !RTL_CHAR_RE.test(rest)) break;
    cur = rest;
  }
  return cur;
}

function isRtlText(text) {
  const withoutHtml = String(text || '').replace(/<[^>]*>/g, ' ').replace(LRC_TIMESTAMP_RE, ' ');
  const clean = stripNonRtlLeadingTags(withoutHtml);

  let rtlCount = 0;
  let ltrCount = 0;
  let firstLetterIsRtl = null;

  for (const ch of clean) {
    if (RTL_CHAR_RE.test(ch)) {
      rtlCount++;
      if (firstLetterIsRtl === null) firstLetterIsRtl = true;
    } else if (LETTER_RE.test(ch)) {
      ltrCount++;
      if (firstLetterIsRtl === null) firstLetterIsRtl = false;
    }
  }

  if (rtlCount === 0 && ltrCount === 0) return false;
  if (rtlCount > ltrCount) return true;
  if (rtlCount < ltrCount) return false;
  return Boolean(firstLetterIsRtl);
}

if (typeof window !== 'undefined') {
  window.RTL_CHAR_RE = RTL_CHAR_RE;
  window.RTL_STRONG_RE = RTL_STRONG_RE;
  window.isRtlLanguageCode = isRtlLanguageCode;
  window.isRtlText = isRtlText;
}

if (typeof module !== 'undefined') {
  module.exports = { isRtlText, isRtlLanguageCode, RTL_CHAR_RE, RTL_STRONG_RE };
}
