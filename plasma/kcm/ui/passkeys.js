// The passkey section's words (#762; ADR-0027, amendment of 2026-12-26): the websites before the PIN, the
// accounts after it, and what a person reads before they delete a passkey. The names come from websites,
// so the section shows them as plain text and never as markup.
.pragma library

// A passkey can exist that the computer has no record of.
var unlisted = "There may be others: a website that does not ask for its passkey to be remembered is not listed.";

// Where the passkeys are that this list does not show.
var portable = "Passkeys you can copy to another computer are not listed here. You find and delete them in KeePassXC.";

// The names in websitesJson; null when the Agent could not say, which is not the same as none.
function websites(websitesJson) {
    try { var list = JSON.parse(websitesJson); return Array.isArray(list) ? list : null; } catch (e) { return null; }
}

// What the section says while the accounts are hidden.
function introduction(websitesJson) {
    var list = websites(websitesJson);
    if (list === null) return "Linux Hello cannot say which websites have a passkey here.";
    if (list.length === 0) return "No website has a passkey on this computer. " + unlisted;
    return "";
}

// What the frame says while the passkeys are hidden: the PIN opens it, and what is inside.
function lockedTitle() {
    return "Type your PIN to see your passkeys";
}
function lockedWords(list) {
    return "The accounts are hidden, so that nobody else at this computer reads them. You have passkeys for "
        + (list.length === 1 ? "this website:" : "these " + list.length + " websites:");
}

// The passkeys by website, those of one website together; the first of each carries the website's name.
function arranged(list) {
    var websites = [];
    list.forEach(function (p) { if (websites.indexOf(p.website) < 0) websites.push(p.website); });
    websites.sort();
    var rows = [];
    websites.forEach(function (website) {
        list.filter(function (p) { return p.website === website; }).forEach(function (p, place) {
            rows.push(Object.assign({}, p, { first: place === 0 }));
        });
    });
    return rows;
}

// What is asked before a passkey is deleted.
function question(passkey) {
    return "Delete the passkey of " + account(passkey) + " at " + passkey.website + "?";
}

// The open list; null while it is closed.
function open(passkeysJson) {
    if (passkeysJson === "") return null;
    try { var list = JSON.parse(passkeysJson); return Array.isArray(list) ? list : null; } catch (e) { return null; }
}

// The account of a passkey: the name the website gave, with the display name when it says more.
function account(passkey) {
    if (passkey.name === "") return passkey.displayName === "" ? "no account name" : passkey.displayName;
    if (passkey.displayName === "" || passkey.displayName === passkey.name) return passkey.name;
    return passkey.name + " (" + passkey.displayName + ")";
}

// When it was made, in the person's own way of writing dates.
function made(passkey, locale) {
    return "made " + new Date(passkey.createdAt * 1000).toLocaleDateString(locale, 1);
}

// What the person reads before the passkey is deleted.
function warning() {
    return "This cannot be undone. Make sure that you can sign in to this website in another way.\n\nThe website will still show the passkey in your account there. Remove it there too.";
}

// The words for passkeysResult.
function resultText(result) {
    if (result === "" || result === "open") return "";
    if (result === "opening") return "Checking your PIN…";
    if (result === "deleting") return "Deleting…";
    if (result === "deleted") return "The passkey is deleted.";
    if (result === "closed") return "Your passkeys are hidden again. Type your PIN to see them.";
    if (result.indexOf("failure: not-recognised") === 0) return "The PIN is not right.";
    if (result.indexOf("locked") === 0) return "The PIN is locked after too many wrong tries. Try again later.";
    if (result === "failure: timeout" || result === "NoAnswer") return "No PIN arrived in time.";
    if (result === "Damaged") return "The list of passkeys on this computer is damaged. Starting over, under PIN, deletes it.";
    if (result === "InvalidArgument") return "That passkey was deleted already.";
    return "Linux Hello could not do that (" + result + ").";
}
