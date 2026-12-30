// The passkey file section's logic: when it shows, the checks made before the Agent is asked, and the
// words for how a set-up ended (#704). No PIN and no password is ever written to a log.
.pragma library

// The longest password, in bytes: the most the TPM keeps (ADR-0035).
var LONGEST = 128;

// Whether the person has a passkey file, from passkeyFileJson; null when it is not known.
function exists(fileJson) {
    try { var f = JSON.parse(fileJson); return f ? !!f.exists : null; } catch (e) { return null; }
}

// Whether the page speaks of the file at all: there is one, or a rule sends a website to it. Without such a rule the file
// would stay empty, and nobody needs to choose a password for it.
function inUse(fileJson, policyJson) {
    if (exists(fileJson) === true) return true;
    try { return /^(user\.)?rp_class\.[^\n]*\.provider = "keepassxc"\s*$/m.test(JSON.parse(policyJson).toml); } catch (e) { return false; }
}

// How many bytes the text takes as UTF-8, which is how it reaches the Agent: each %XX of the encoded
// form is one byte. Qt's Array.from splits an emoji in two, so characters are not counted here.
function bytes(text) {
    return encodeURIComponent(text).replace(/%../g, "x").length;
}

// Why the password cannot be sent, or "" when it can. A new file's password is typed twice, because a
// typing mistake would lock the person out of the file.
function problem(password, again, fileJson) {
    if (bytes(password) > LONGEST) return "The password is too long: it may have at most " + LONGEST + " bytes. An accented letter counts as two.";
    if (exists(fileJson) !== true && password !== again) return "The two passwords are not the same.";
    return "";
}

// Where the database is, as people type it (docs/passkey-file.md).
var PLACE = "~/.local/share/linuxhello/passkeys.kdbx";

// What the section says before anything is typed: what this is, and that it is encrypted.
function introduction(fileJson) {
    return "Most passkeys stay in this computer's security chip and can never leave it. Those that you also want on another computer go into an encrypted KeePassXC database, which you protect with a password.";
}
// Which websites use it. There is no switch for this on the page.
function websites() {
    return "Only the websites that a rule sends there use it. The administrator of this computer sets such a rule; this page has no switch for it.";
}
// What the password is for: a new database, or one that is there.
function passwordWords(fileJson) {
    return exists(fileJson) === true
        ? "If Linux Hello cannot open the database any more, for example after you started over or copied it from another computer, type its password here once."
        : "Choose a password for the database and keep it somewhere safe: without it nobody can open the database elsewhere, not even with your PIN.";
}
// What the person can do with the database that is there.
function nextSteps() {
    return "To look inside, install the password manager KeePassXC, choose Open Database there and use the password of the database. To use the passkeys on another computer, copy the file to the same place there. Keep passwords out of this database: Linux Hello only opens it while it holds nothing but passkeys.";
}

// The words for passkeyFileResult: how the last set-up ended.
function resultText(result) {
    if (result === "") return "";
    if (result === "running") return "Setting up the database…";
    if (result === "ready") return "Your passkey database is ready. Linux Hello opens it with your PIN.";
    if (result.indexOf("failure: not-recognised") === 0) return "The PIN is not right. Nothing was changed.";
    if (result.indexOf("locked") === 0) return "The PIN is locked after too many wrong tries. Try again later.";
    if (result === "failure: timeout" || result === "NoAnswer" || result === "Unavailable") return "Linux Hello did not answer. Nothing was changed.";
    if (result.indexOf("failure") === 0) return "The database was not set up. Your PIN was right, so either the password does not open the database, it holds something besides passkeys, or the program that opens it did not run.";
    return "The database was not set up (" + result + ").";
}
