// The status section's words: each condition of GetStatus in the page's own words, chosen by its
// code. The Agent's sentences name linuxhello-ctl, a command the page never runs, so they are not
// shown (#454). An unknown code is shown as a generic line with its severity.
.pragma library

// The words for a code; `detail` is what follows ":" in codes such as "pin-expires-soon:5".
function words(code, detail) {
    switch (code) {
    case "tpm-cleared": return "The TPM no longer holds the key your PIN opens. Your PIN cannot be used until your Linux Hello enrolment is reset.";
    case "policy-pin-only": return "Sign-in with the face or a finger is off, because a policy file could not be loaded. The PIN still works.";
    case "context-unsatisfiable": return "Linux Hello cannot sign you in to " + (detail || "one place") + " with the methods the policy allows there.";
    case "pin-lock-damaged": return "The record of wrong PINs is damaged, so the PIN is refused until an administrator repairs it.";
    case "pin-locked": return "The PIN is locked after too many wrong tries" + (detail ? " for " + Math.ceil(Number(detail) / 60) + " minutes" : "") + ".";
    case "pin-paused": return "Every PIN on this computer is paused, because too many wrong PINs were typed on it. A few more could lock its security chip for a long time. You can use your PIN again in at most " + detail + (detail === "1" ? " minute." : " minutes.");
    case "pin-pause-near": return "Many wrong PINs were typed on this computer. After " + detail + " more, every PIN on it is paused for a while.";
    case "tpm-dictionary-limit-low": return "The TPM allows only a few wrong PINs, so Linux Hello locks the PIN early to protect it.";
    case "software-tpm": return "The security chip (TPM) of this computer is only software, as in a virtual machine. It protects a PIN and passkeys less than a real one. A new PIN can be set only if an administrator allows it; a PIN that is set keeps working.";
    case "pin-expires-soon": return "Your PIN expires " + (detail === "0" ? "today" : detail === "1" ? "tomorrow" : "in " + detail + " days") + ". Change it on the page PIN.";
    case "wrong-pins": return wrongPins(detail);
    case "pin-expired": return "Your PIN has expired. Change it on the page PIN to use it again.";
    default: return "Linux Hello reports a condition it has no words for here: " + code + ".";
    }
}

// How many wrong PINs somebody typed, and when in the person's own way of writing it, from "8,1766700000,1766700900".
function wrongPins(detail) {
    var parts = detail.split(",").map(Number);
    if (parts.length !== 3 || parts.some(isNaN)) return "Somebody typed wrong PINs for your account.";
    var from = when(parts[1]), until = when(parts[2]);
    return "Somebody typed " + parts[0] + " wrong PINs for your account" + (from === until ? ", on " + from : ", between " + from + " and " + until) + ". If that was not you and somebody may have seen your PIN, choose a new one on the page PIN.";
}
function when(seconds) { return new Date(seconds * 1000).toLocaleString(Qt.locale(), 1); }

// The rows to show for a statusJson text: [{severity, text}], the severe ones first. `null`, an
// empty list or text that is not JSON shows nothing. `without` is a code that the page shows in another way.
function rows(statusJson, without) {
    var list;
    try { list = JSON.parse(statusJson); } catch (e) { return []; }
    if (!Array.isArray(list)) return [];
    var out = list.filter(function (item) { return item[0] !== without; }).map(function (item) {
        var code = String(item[0]);
        var at = code.indexOf(":");
        return {
            severity: String(item[1]),
            seen: code.split(":")[0] === "wrong-pins", // the person can say that they have seen it
            text: at < 0 ? words(code, "") : words(code.slice(0, at), code.slice(at + 1).trim()),
        };
    });
    var rank = { severe: 0, warning: 1 };
    out.sort(function (a, b) { return (rank[a.severity] ?? 2) - (rank[b.severity] ?? 2); });
    return out;
}

// How things stand, for the box at the top of each page and for each method on the overview: { mood, headline, detail }. The
// mood is "good" for what works, "bad" for what does not and "todo" for what is not set up yet. `null` while nothing is known.
// `facts` holds hasPin, fingers, noReader, hasFace, noCamera and websites as the sections read them, `locked` (the Agent's
// sentence for a locked PIN, or empty), `paused` (the minutes of a paused PIN, or 0) and `codes`, the conditions the Agent reports.
function state(mood, headline, detail) { return { mood: mood, headline: headline, detail: detail || "" }; }

function codes(statusJson) {
    try { return JSON.parse(statusJson).map(function (item) { return String(item[0]).split(":")[0]; }); } catch (e) { return []; }
}

// The minutes until no PIN is paused any more, at most; 0 when none is paused.
function pausedMinutes(statusJson) {
    var found;
    try { found = JSON.parse(statusJson).filter(function (item) { return String(item[0]).split(":")[0] === "pin-paused"; })[0]; } catch (e) { return 0; }
    return found ? Number(String(found[0]).split(":")[1]) || 1 : 0;
}

function pinState(facts) {
    var has = function (code) { return facts.codes.indexOf(code) >= 0; };
    if (facts.hasPin === null) return null;
    if (!facts.hasPin) return state("todo", "You have no PIN yet", "Start here: a finger and your face work only once it is set.");
    if (facts.locked) return state("bad", facts.locked.replace(/\.$/, ""), "Too many wrong PINs were typed.");
    if (has("pin-paused")) return state("bad", "Your PIN is paused", "Too many wrong PINs were typed on this computer. You can use it again in at most " + facts.paused + (facts.paused === 1 ? " minute" : " minutes") + ". Your account password still works.");
    if (has("tpm-cleared") || has("pin-lock-damaged")) return state("bad", "Your PIN cannot be used");
    if (has("pin-expired")) return state("bad", "Your PIN has expired", "Choose a new one to use it again.");
    return state("good", "Your PIN is set and working");
}

function fingerState(facts) {
    if (facts.noReader) return state("bad", "Fingerprints do not work on this computer");
    if (facts.fingers === null) return null;
    if (facts.fingers.length === 0) return state("todo", "No finger is recorded yet");
    if (facts.codes.indexOf("policy-pin-only") >= 0) return state("bad", "Your fingers are switched off", "A policy file could not be loaded, so only the PIN works.");
    return state("good", facts.fingers.length === 1 ? "One finger can sign you in" : facts.fingers.length + " fingers can sign you in");
}

function faceState(facts) {
    if (facts.noCamera) return state("bad", "Your face cannot be used on this computer yet");
    if (facts.hasFace === null) return null;
    if (!facts.hasFace) return state("todo", "Your face is not set up");
    if (facts.codes.indexOf("policy-pin-only") >= 0) return state("bad", "Your face is switched off", "A policy file could not be loaded, so only the PIN works.");
    return state("good", "Your face can sign you in");
}

function passkeyState(facts) {
    if (facts.hasPin === false) return state("todo", "Passkeys need a PIN first", "Choose one on the page PIN.");
    if (facts.websites === null) return null;
    var n = facts.websites.length;
    if (n === 0) return state("todo", "You have no passkeys on this computer yet");
    return state("good", "You can sign in to " + (n === 1 ? "one website" : n + " websites") + " without a password");
}

// The overview's own headline. A locked PIN has a box of its own there.
function overallState(facts, rows) {
    if (facts.hasPin === null) return null;
    if (!facts.hasPin) return state("todo", "Linux Hello is not set up yet", "Choose a PIN first, on the page PIN.");
    if (rows.some(function (row) { return row.severity === "severe"; })) return state("bad", "Linux Hello needs your attention", "What is wrong stands below.");
    return state("good", "Linux Hello is working");
}
