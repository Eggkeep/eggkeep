// The PIN section's logic: the rules in words, the checks made before the Agent is asked, and the
// words for how a change ended (#455). The checks are the same as linuxhello-ctl's, so a PIN refused
// here would be refused by the Agent too. No PIN is ever written to a log.
.pragma library

function kindWords(kind) {
    switch (kind) {
    case "digits": return "a digit";
    case "lowercase": return "a lower-case letter";
    case "uppercase": return "an upper-case letter";
    case "special": return "a character that is not a letter or a digit";
    default: return kind;
    }
}

function hasKind(text, kind) {
    switch (kind) {
    case "digits": return /[0-9]/.test(text);
    case "lowercase": return text !== text.toUpperCase();
    case "uppercase": return text !== text.toLowerCase();
    case "special": return /[^\p{L}\p{N}]/u.test(text);
    default: return false;
    }
}

// The rules in one sentence, from rulesJson; empty when they are not known.
function rulesSentence(rulesJson) {
    var r;
    try { r = JSON.parse(rulesJson); } catch (e) { return ""; }
    if (!r) return "";
    var s = "A PIN has " + r.min + " to " + r.max + " characters";
    (r.required || []).forEach(function (k) { s += ", with at least " + kindWords(k); });
    (r.disallowed || []).forEach(function (k) { s += ", and no " + kindWords(k).replace(/^an? /, ""); });
    return s + ".";
}

// Why the new PIN cannot be sent, or "" when it can: the two entries differ, or a rule is broken.
function problem(newPin, again, rulesJson) {
    if (newPin !== again) return "The two new PINs are not the same.";
    var r;
    try { r = JSON.parse(rulesJson); } catch (e) { r = null; }
    if (!r) return "";
    // Characters as the Agent counts them; Qt's Array.from would split an emoji in two.
    var length = [...newPin].length;
    if (/^\s*password\s*$/i.test(newPin)) return "The new PIN cannot be the word \"password\": at a sign-in it asks for your account password.";
    if (length < r.min) return "The new PIN is too short: it needs at least " + r.min + " characters.";
    if (length > r.max) return "The new PIN is too long: it may have at most " + r.max + " characters.";
    for (var i = 0; i < (r.required || []).length; i++)
        if (!hasKind(newPin, r.required[i])) return "The new PIN needs " + kindWords(r.required[i]) + ".";
    for (var j = 0; j < (r.disallowed || []).length; j++)
        if (hasKind(newPin, r.disallowed[j])) return "The new PIN may not have " + kindWords(r.disallowed[j]) + ".";
    return "";
}

// Whether the words for pinResult ask the person to wait; they are then red, so that nobody misses them.
function waiting(pinResult) {
    return pinResult === "running";
}

// Whether the person has a PIN, from pinJson; null when it is not known.
function isSet(pinJson) {
    try { var p = JSON.parse(pinJson); return p ? !!p.set : null; } catch (e) { return null; }
}

// The words for pinResult: how the last set or change ended. `first` is whether there was no PIN: the computer then asks
// for the account password.
function resultText(pinResult, first) {
    if (pinResult === "" ) return "";
    if (pinResult === "running") return (first ? "Type your account password in the window that opens. After that, please wait" : "Please wait") + ": this can take up to 40 seconds.";
    if (first && pinResult.indexOf("cancelled") === 0) return "No PIN was set.";
    if (first && pinResult.indexOf("failure: not-recognised") === 0) return "The account password was not right. No PIN was set.";
    if (pinResult === "success") return "Done. Your PIN is saved.";
    if (pinResult.indexOf("failure: not-recognised") === 0) return "The current PIN is not right. Nothing was changed.";
    if (pinResult.indexOf("failure: software-tpm") === 0) return "No PIN was set. The security chip (TPM) of this computer is only software, as in a virtual machine, and the rules here ask for a real one. An administrator can allow it.";
    if (pinResult.indexOf("locked") === 0 || pinResult.indexOf("failure: locked") === 0) return "The PIN is locked after too many wrong tries. Try again later.";
    if (pinResult === "Unavailable" || pinResult === "NoAnswer") return "Linux Hello did not answer. Nothing was changed.";
    if (pinResult === "Refused" || pinResult === "InvalidArgument") return "Linux Hello refused the PIN. Nothing was changed.";
    return "The PIN was not changed (" + pinResult + ").";
}

// What the Agent says about a locked PIN, such as "Your PIN is locked for 3 minutes."; empty when it is not locked.
function lockedSentence(statusJson) {
    try {
        var found = JSON.parse(statusJson).filter(function (item) { return item[0] === "pin-locked"; })[0];
        return found ? String(found[2]) : "";
    } catch (e) { return ""; }
}

// How many minutes the PIN stays locked, from that sentence; 0 when it is not locked or the sentence names none.
function lockedMinutes(statusJson) {
    var number = /(\d+) minute/.exec(lockedSentence(statusJson));
    return number ? Number(number[1]) : 0;
}

// What still works while the PIN is locked, or paused with every other PIN on the computer, and what the account password can
// do. During a pause no finger and no face is named: right after a start neither is a way in.
function wayOut(paused) {
    return paused
        ? "Your account password still works. You can also unlock the PIN now with it: nothing is deleted. After that you have three wrong tries. This works once, until the computer has forgotten enough of the wrong PINs."
        : "Your account password, your fingers and your face still work. You can also unlock the PIN now with your account password: nothing is deleted. That works once, until you have used the right PIN.";
}

// The words for lockResult: how ending the lock with the account password is going, or ended (#792).
function lockText(lockResult) {
    if (lockResult === "") return "";
    if (lockResult === "unlocking") return "Type your account password in the window that opens.";
    if (lockResult === "unlocked") return "Done. You can use your PIN again.";
    if (lockResult.indexOf("cancelled") === 0) return "Your PIN is still locked.";
    if (lockResult === "LimitReached") return "This works only once, and you have used it. Please wait until the time is over; your account password works meanwhile.";
    if (lockResult === "InvalidArgument") return "Your PIN is not locked any more.";
    if (lockResult.indexOf("failure: not-recognised") === 0) return "The account password was not right. Your PIN is still locked.";
    return "Linux Hello could not do that. Your PIN is still locked.";
}
