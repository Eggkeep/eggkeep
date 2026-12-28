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
    case "tpm-dictionary-limit-low": return "The TPM allows only a few wrong PINs, so Linux Hello locks the PIN early to protect it.";
    case "pin-expires-soon": return "Your PIN expires " + (detail === "0" ? "today" : detail === "1" ? "tomorrow" : "in " + detail + " days") + ". Change it on the page PIN.";
    case "pin-expired": return "Your PIN has expired. Change it on the page PIN to use it again.";
    default: return "Linux Hello reports a condition it has no words for here: " + code + ".";
    }
}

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
            text: at < 0 ? words(code, "") : words(code.slice(0, at), code.slice(at + 1)),
        };
    });
    var rank = { severe: 0, warning: 1 };
    out.sort(function (a, b) { return (rank[a.severity] ?? 2) - (rank[b.severity] ?? 2); });
    return out;
}

// What the overview says about each way to sign in: [{kind, name, ready, text}]. `hasPin`, `fingers` and `hasFace` are null
// while nothing is known; `noReader` and `noCamera` say that this computer cannot do it. An unknown one is left out.
function summary(hasPin, fingers, noReader, hasFace, noCamera) {
    var out = [];
    function add(kind, name, ready, text) { out.push({ kind: kind, name: name, ready: ready, text: text }); }
    if (hasPin !== null)
        add("pin", "PIN", hasPin, hasPin ? "Your PIN is set." : "You have no PIN yet. Start here: a finger and your face work only once it is set.");
    if (noReader) add("fingerprint", "Fingerprint", false, "This computer has no fingerprint reader that Linux Hello can use.");
    else if (fingers !== null)
        add("fingerprint", "Fingerprint", fingers.length > 0, fingers.length === 0 ? "No finger is recorded." : fingers.length === 1 ? "One finger is recorded." : fingers.length + " fingers are recorded.");
    if (noCamera) add("face", "Face", false, "Your face cannot be used on this computer yet. The page Face says what is missing.");
    else if (hasFace !== null) add("face", "Face", hasFace, hasFace ? "Your face is set up." : "Your face is not set up.");
    return out;
}
