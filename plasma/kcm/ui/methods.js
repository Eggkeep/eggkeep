// The table of where each method works (#456), from the policy in force (GetEffectivePolicy): for
// each context, which of the PIN, the fingerprint and the face it allows, and whether the
// administrator manages it (a padlock; the page never changes it). A change writes only the
// person's own layer; the Agent refuses anything the defaults or the administrator do not allow,
// and the page only shows that.
.pragma library
.import "pinwindow.js" as PinWindow

var CONTEXTS = ["login", "unlock", "sudo", "session"];
var METHODS = ["pin", "fingerprint", "face"];

// The methods of each context in the policy text ("context.unlock.methods = [\"pin\", \"face\"]").
function effectiveMethods(toml) {
    var out = {};
    String(toml).split("\n").forEach(function (line) {
        var m = /^context\.([a-z]+)\.methods = \[(.*)\]\s*$/.exec(line);
        if (m) out[m[1]] = (m[2].match(/"([^"]*)"/g) || []).map(function (q) { return q.slice(1, -1); });
    });
    return out;
}

// The table for policyJson: [{context, managed, methods: {pin, fingerprint, face}}].
function table(policyJson) {
    var p;
    try { p = JSON.parse(policyJson); } catch (e) { return []; }
    if (!p) return [];
    var methods = effectiveMethods(p.toml);
    var managed = p.managed || [];
    return CONTEXTS.filter(function (c) { return methods[c] !== undefined; }).map(function (c) {
        var row = { context: c, managed: managed.indexOf("context." + c + ".methods") >= 0, methods: {} };
        METHODS.forEach(function (m) { row.methods[m] = methods[c].indexOf(m) >= 0; });
        return row;
    });
}

// The methods the table offers on this computer: the PIN always, the fingerprint and the face unless
// the Agent answered "null", which means that it cannot reach a reader or Howdy. Before the first
// answer the texts are empty and every method is offered. This decides only what is shown: a method
// left out here stays in the policy as it was.
function offered(fingersJson, faceJson) {
    return METHODS.filter(function (m) {
        return !(m === "fingerprint" && fingersJson === "null") && !(m === "face" && faceJson === "null");
    });
}

// What the table shows for `method` in a row: "switch", or why there is none. A switch that is moved and changes nothing
// looks like a fault, so there is one only where the person's own choice counts. "never": a passkey takes no face, whatever
// the policy says (P-77). "admin": the face for administrator tasks is off, and only an administrator's file turns it on;
// a person's own layer cannot (ADR-0018).
function cell(row, method) {
    if (method !== "face") return "switch";
    if (row.context === "session") return "never";
    return row.context === "sudo" && !row.methods.face ? "admin" : "switch";
}

// What the face is worth for a passkey (P-77), said where the table has the face at all; otherwise empty.
function passkeyNote(policyJson, offeredMethods) {
    var session = table(policyJson).filter(function (r) { return r.context === "session"; })[0];
    if (!session || offeredMethods.indexOf("face") < 0) return "";
    return "A passkey never accepts your face: it asks for your PIN or a finger.";
}

// The person's layer `text` with the methods of `context` set to `list`, every other line kept.
function withMethods(text, context, list) {
    var line = "methods = [" + list.map(function (m) { return "\"" + m + "\""; }).join(", ") + "]";
    var lines = String(text).split("\n");
    var header = "[context." + context + "]";
    var at = lines.findIndex(function (l) { return l.trim() === header; });
    if (at < 0) {
        var base = String(text).replace(/\n*$/, "");
        return (base ? base + "\n\n" : "") + header + "\n" + line + "\n";
    }
    for (var i = at + 1; i < lines.length && !/^\s*\[/.test(lines[i]); i++) {
        if (/^\s*methods\s*=/.test(lines[i])) { lines[i] = line; return lines.join("\n"); }
    }
    lines.splice(at + 1, 0, line);
    return lines.join("\n");
}

// The words for policyResult: how the last save of the person's own layer ended.
function saveResultText(policyResult) {
    if (policyResult === "") return "";
    if (policyResult === "saving") return PinWindow.askingText();
    if (policyResult === "saved") return "Saved.";
    if (policyResult === "LimitReached" || policyResult === "failure: timeout" || policyResult.indexOf("locked") === 0 || policyResult.indexOf("cancelled") === 0) return PinWindow.endedText(policyResult);
    if (policyResult === "Unavailable" || policyResult === "NoAnswer") return "Linux Hello did not answer. Nothing was changed.";
    if (policyResult === "InvalidPolicy") return "That change is not allowed by the policy; nothing was saved.";
    if (policyResult === "InvalidArgument") return "Set a PIN first: changing where each method works needs your PIN.";
    if (policyResult.indexOf("failure") === 0) return "Linux Hello did not save that change, and does not know why. Nothing was changed.";
    return "The change was not saved (" + policyResult + ").";
}

// The changes that wait for Apply, `changes` = [{ context, method, on }, …], after one more switch was toggled. A switch
// that is back at what the policy says is no change, and a managed row takes none.
function withChange(changes, policyJson, context, method, on) {
    var row = table(policyJson).filter(function (r) { return r.context === context; })[0];
    if (!row || row.managed) return changes;
    var rest = changes.filter(function (c) { return c.context !== context || c.method !== method; });
    return row.methods[method] === on ? rest : rest.concat([{ context: context, method: method, on: on }]);
}

// The change of one switch among `changes`, or null.
function changeOf(changes, context, method) {
    return changes.filter(function (c) { return c.context === context && c.method === method; })[0] || null;
}

// The person's own layer with all `changes` made: one text for one PIN.
function changedLayer(userPolicy, policyJson, changes) {
    var text = userPolicy;
    table(policyJson).forEach(function (row) {
        if (row.managed || !changes.some(function (c) { return c.context === row.context; })) return;
        text = withMethods(text, row.context, METHODS.filter(function (m) {
            var change = changeOf(changes, row.context, m);
            return change ? change.on : row.methods[m];
        }));
    });
    return text;
}

// A change in words: "the fingerprint for administrator tasks".
function words(change) {
    var method = { pin: "the PIN", fingerprint: "the fingerprint", face: "the face" }[change.method] || change.method;
    var where = { login: "logging in", unlock: "unlocking the screen", sudo: "administrator tasks", session: "passkeys in apps" }[change.context] || change.context;
    return method + " for " + where;
}

// What waits, for the line above Apply: "Not applied yet: turn off the fingerprint for administrator tasks."
function waitingText(changes) {
    if (changes.length === 0) return "";
    return "Not applied yet: " + changes.map(function (c) { return "turn " + (c.on ? "on " : "off ") + words(c); }).join("; ") + ".";
}

// What to say when methods were turned on and the policy in force, read again after the save, still has them off:
// a person's own layer only makes the rules stricter (ADR-0018). Empty when all changes are in force.
function notInForce(changes, policyJson) {
    var rows = table(policyJson);
    var off = changes.filter(function (c) {
        var row = rows.filter(function (r) { return r.context === c.context; })[0];
        return c.on && row && !row.methods[c.method];
    });
    return off.length === 0 ? "" : "This stays off: only the administrator of this computer can turn on " + off.map(words).join(", or ") + ".";
}

// Whether to explain the face for sudo: this computer has the face, and sudo does not take it.
function explainsFaceForSudo(policyJson, offered) {
    var row = table(policyJson).filter(function (r) { return r.context === "sudo"; })[0];
    return !!row && offered.indexOf("face") >= 0 && !row.methods.face;
}

// Why the face is off for sudo, and that an administrator can allow it (#774).
function faceForSudoText() {
    return "sudo does not take your face unless the administrator of this computer allows it, at their own risk: whoever gets a picture of you accepted by the camera could then control the whole computer. An infrared camera should make that harder, but nobody has tested how much, and Linux Hello cannot tell a living person from a picture.";
}

// How the administrator allows it. The administrator's file decides alone; the row then shows a padlock.
function faceForSudoSteps() {
    return "As administrator, run these two lines in a terminal:\n"
        + "sudo mkdir -p /etc/linuxhello/policy.d\n"
        + "printf '[context.sudo]\\nmethods = [\"pin\", \"fingerprint\", \"face\"]\\n' | sudo tee /etc/linuxhello/policy.d/50-sudo-face.toml\n"
        + "To undo it: sudo rm /etc/linuxhello/policy.d/50-sudo-face.toml";
}

// Where `method` may be used, for the overview: "Allowed for: logging in, unlocking the screen, sudo." from policyJson; empty
// when the policy is not known. A passkey never accepts the face, whatever the policy says (ADR-0020).
function worksFor(policyJson, method) {
    var names = { login: "logging in", unlock: "unlocking the screen", sudo: "administrator tasks", session: "passkeys in apps" };
    var rows = table(policyJson);
    if (rows.length === 0) return "";
    var places = rows.filter(function (row) { return row.methods[method] && !(method === "face" && row.context === "session"); })
                     .map(function (row) { return names[row.context]; });
    return places.length ? "Allowed for: " + places.join(", ") + "." : "Not allowed anywhere.";
}
