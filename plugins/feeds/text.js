// Rules for texts that come from elsewhere.

// The first letters of a text. An emoji is two of them here, and with half of one at its end nobody could read the text.
exports.cut = (text, most) => text.slice(0, most).replace(/[\uD800-\uDBFF]$/, "");

// “https://name:password@www.example.org”: what stands before the name of the website, also with “%40” for the “@”.
exports.LOGIN = /^https:\/\/[^/\\?#]*(@|%40)/i;

const isToken = part => part.replace(/[_-]/g, "").length >= 20 && /\d/.test(part) && /[a-z]/i.test(part);
const isLogin = text => /:./s.test(text) || text.split(/[^a-z0-9_-]+/i).some(isToken);
const any = text => text.split("://").slice(1).some(rest => {
  const site = rest.match(/^[^\s\x00-\x1f\x7f-\x9f/\\?#"<>]*/)[0];
  return isLogin(site.slice(0, Math.max(0, site.lastIndexOf("@"))));
});
// An address inside of another one has “%3A%2F%2F”, and one in JSON “:\/\/”.
const unwrapped = text => text.replace(/%([0-7][0-9a-f])/gi, (_, hex) => String.fromCharCode(parseInt(hex, 16))).replace(/\\(?=[\\/])/g, "");

// Whether there is an address with a password in it, anywhere in a text. All that this plugin keeps goes into every backup, which is no place for
// one. These are the rules of the launcher for the lines that somebody types, and a test tries both with the same addresses.
exports.hasPassword = text => any(text) || (/[%\\]/.test(text) && any(unwrapped(text)));
