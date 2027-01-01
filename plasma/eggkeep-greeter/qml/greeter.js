// What the Eggkeep Greeter shows, worked out from greetd's state without Qt or greetd, so that
// tests/tst_greeter.qml can check every state of the login board D (ADR-0028, amendment of
// 2026-11-22). Part of the greeter (C4 component greeter).
//
// The state object `s` has the fields of the Greetd QML object, already parsed:
//   phase      idle | waiting | asking | refused | signed-in | started | failed | no-greetd
//   question   PAM's question while phase is asking, such as "PIN (or use the fingerprint sensor
//              or the camera, then press Enter):" from pam_eggkeep or "Password:" from pam_unix
//   secret     whether the answer is hidden
//   lines      the attempt's info and error lines, [{kind: "info" | "error", text}]
// and what the window knows besides greetd:
//   reachable  whether the Eggkeep Agent answered Ping; false shows the warning of square 7
//   desktop    the name of the chosen desktop, for "Starting Plasma (Wayland)…"
//   attempt    what the Agent says about the sign-in that runs: `available` and `active` methods, `outcomes`
//              per method and `result` (the state of the Auth Prompt, see prompt.js); {} when it says nothing
//   password   whether the person chose to sign in with the account password
//   powerFailed  whether the last restart or shutdown was refused
//   capsLock   whether Caps Lock is on
.pragma library

var UNAVAILABLE = "Eggkeep is not running. Sign in with your account password. "
    + "Your passkeys stay locked until it works again.";

function hasError(s) {
    return (s.lines || []).some(function (l) { return l.kind === "error"; });
}

function signedIn(s) {
    return s.phase === "signed-in" || s.phase === "started";
}

// The coloured cards above the field, top to bottom: {severity: info | warning | severe | success,
// text}. A PAM error line stays red and an info line blue; the greeter adds no sentence of its own
// to a PAM line.
function cards(s) {
    var out = [];
    if (s.reachable === false) {
        out.push({ severity: "warning", text: UNAVAILABLE });
    }
    (s.lines || []).forEach(function (l) {
        out.push({ severity: l.kind === "error" ? "severe" : "info", text: l.text });
    });
    if (s.password && !signedIn(s)) {
        out.push({ severity: "warning", text: PASSWORD_WARNING });
    }
    if (s.powerFailed) {
        out.push({ severity: "severe", text: POWER_FAILED });
    }
    if (faceWaits(s)) {
        out.push({ severity: "success", text: FACE_SEEN });
    }
    if (s.capsLock && hiddenAnswer(s)) {
        out.push({ severity: "warning", text: CAPS_LOCK });
    }
    if (s.phase === "refused" && !hasError(s)) {
        out.push({ severity: "severe", text: "Not signed in." });
    }
    if (signedIn(s)) {
        out.push({ severity: "success", text: "Starting " + (s.desktop || "the desktop") + "…" });
    }
    return out;
}

// The texts that are in `now` and were not in `before`: what a screen reader has not said yet.
function newTexts(before, now) {
    return now.filter(function (text) { return before.indexOf(text) < 0; });
}

// The ring around the picture: busy (blue, dashed) while signing in, success (green), error (red)
// after an error line, off (grey) while Eggkeep is not running.
function ring(s) {
    if (signedIn(s)) return "success";
    if (hasError(s) || s.phase === "refused" || s.phase === "failed" || s.phase === "no-greetd") {
        return "error";
    }
    if (s.reachable === false) return "off";
    return "busy";
}

// Whether the field is shown: only while PAM asks.
function asking(s) {
    return s.phase === "asking";
}

// Whether PAM asks for something that is not shown while it is typed.
function hiddenAnswer(s) {
    return asking(s) && s.secret === true;
}

// The grey word inside the field.
function placeholder(s) {
    var q = (s.question || "").toLowerCase();
    if (q.indexOf("pin") === 0) return "PIN";
    if (q.indexOf("password") >= 0) return "Password";
    return "";
}

// What to do when greetd's phase changes: "again" starts the next attempt at once (PAM refused an
// answer the person gave), "wait" waits for the person (PAM refused without a question, as on a
// lockout, so starting again at once would loop), "start" starts the chosen desktop, "quit"
// closes the window, "" nothing.
function next(phase, answered) {
    if (phase === "refused") return answered ? "again" : "wait";
    if (phase === "signed-in") return "start";
    if (phase === "started") return "quit";
    return "";
}

// The line pam_eggkeep sends when it cannot reach the Agent, or when the Agent left in the middle
// of the attempt (UNAVAILABLE_LINE in crates/pam-eggkeep/src/client.rs). PAM then goes on to the
// account password for the rest of that attempt.
var MODULE_UNAVAILABLE = "Eggkeep is not available. Use your account password.";

// Whether to start one new attempt because Eggkeep was not there for this one: the Agent may
// have restarted (an update, a crash, its watchdog), and a new attempt reaches the new Agent, so
// the face and the fingerprint work again without restarting the greeter. Not when the person has
// answered or typed something, and only once (`retried`) until Eggkeep asks for a PIN again, so
// an Agent that stays away cannot make the screen start attempts in a loop.
function retry(s, answered, typed, retried) {
    if (answered || typed || retried) return false;
    return (s.lines || []).some(function (l) { return l.text === MODULE_UNAVAILABLE; });
}

// Whether PAM's question is Eggkeep's own (it asks for the PIN): the Agent answered.
function eggkeepAsks(s) {
    return s.phase === "asking" && placeholder(s) === "PIN";
}

// How long after an attempt starts its face check is over, in milliseconds: Howdy looks for a face
// for as long as its own `timeout` (in /etc/howdy/config.ini, 4 seconds by default), and the Agent
// runs face once per attempt. The margin covers the camera's start.
var FACE_WINDOW_MS = 6000;

// Whether to offer "Look at the camera again": Eggkeep's question names the camera, so face
// runs in this attempt; its check is over (`faceOver`), so a person who sat down later can no
// longer be recognised in it; and nothing is typed, so no answer is thrown away. Pressing it starts
// a new attempt, in which the camera looks again (#424).
function offerLookAgain(s, faceOver, typed) {
    return s.phase === "asking" && (s.question || "").indexOf("camera") >= 0 && faceOver && !typed;
}

// Said while the person signs in with the account password: it opens no unlock window (ADR-0029), so a website
// that asks for a passkey asks for the PIN then.
var PASSWORD_WARNING = "With your password your passkeys stay locked. A website that wants one then asks for your PIN.";

// Said when the camera knew the person before anybody touched the computer (faceWaits).
var FACE_SEEN = "Your face is recognised. Press a key or move the mouse to sign in.";

// Said when logind refused a restart or a shutdown (#964).
var POWER_FAILED = "The computer could not be restarted or shut down.";

// Said while Caps Lock is on and the answer is hidden, because nobody would see the wrong letters (#966).
var CAPS_LOCK = "Caps Lock is on.";

// The line that names the keyboard layout, from the names of those that may be in use (#974); "" when none is known.
function layoutName(layouts) {
    return layouts.length === 0 ? "" : "Keyboard: " + layouts.join(" or ");
}

// The keys that change the layout, by the option of the keyboard that says so. Of the many there are, the ones that
// desktops offer first; for another one nothing is said.
var LAYOUT_KEYS = {
    "grp:alt_shift_toggle": "Alt+Shift",
    "grp:ctrl_shift_toggle": "Ctrl+Shift",
    "grp:ctrl_alt_toggle": "Ctrl+Alt",
    "grp:win_space_toggle": "Super+Space",
    "grp:alt_space_toggle": "Alt+Space",
    "grp:ctrl_space_toggle": "Ctrl+Space",
    "grp:shifts_toggle": "Both Shift keys",
    "grp:alts_toggle": "Both Alt keys",
    "grp:ctrls_toggle": "Both Ctrl keys",
    "grp:caps_toggle": "Caps Lock",
    "grp:sclk_toggle": "Scroll Lock",
    "grp:menu_toggle": "The menu key",
    "grp:toggle": "The right Alt key"
};
function layoutKeys(options) {
    var known = (options || "").split(",").filter(function (o) { return LAYOUT_KEYS[o] !== undefined; });
    if (known.length === 0) return "";
    var keys = LAYOUT_KEYS[known[0]];
    return keys + (keys.indexOf("Both") === 0 ? " change it." : " changes it.");
}

// The word that pam_eggkeep takes for "I want to use my account password" (PASSWORD_WORD in crates/eggkeep-dbus).
var PASSWORD_WORD = "password";

function isPasswordWord(text) {
    return (text || "").trim().toLowerCase() === PASSWORD_WORD;
}

// Whether PAM's question is one of Eggkeep's that also takes a finger or a face: the PIN, or while the PIN is locked
// the account password.
function eggkeepWaits(s) {
    var q = s.question || "";
    return s.phase === "asking" && (q.indexOf("PIN") === 0 || q.indexOf("Account password (or") === 0);
}

var METHODS = ["pin", "fingerprint", "face"];
var TITLES = { pin: "PIN", fingerprint: "Finger", face: "Face" };

// The methods this sign-in takes: as the Agent says, and from PAM's question where the Agent says nothing to this
// screen, for example because it started a moment ago.
function usable(s) {
    if (s.reachable === false || s.password) return [];
    var known = (s.attempt || {}).available || [];
    if (known.length > 0) return known;
    if (!eggkeepWaits(s)) return [];
    var q = s.question;
    var out = q.indexOf("PIN") === 0 ? ["pin"] : [];
    if (q.indexOf("fingerprint") >= 0) out.push("fingerprint");
    if (q.indexOf("camera") >= 0) out.push("face");
    return out;
}

// The pictures of the three methods, always all three and in the same order, so that a person sees what this
// computer could take: {method, title, detail, tone}. tone is ready (lit), done (green), failed (red) or off (grey).
function pictures(s) {
    var can = usable(s);
    // Between two questions nothing is known yet: then no picture claims that its method cannot be used.
    var unknown = can.length === 0 && s.phase !== "asking" && s.phase !== "refused" && !s.password;
    var outcomes = (s.attempt || {}).outcomes || {};
    var after_pin = (s.lines || []).some(function (l) { return PIN_FIRST.test(l.text); });
    return METHODS.map(function (m) {
        var p = { method: m, title: TITLES[m], detail: "", tone: "ready" };
        var ended = outcomes[m];
        if (ended === "matched" && !s.password) {
            p.tone = "done";
            p.detail = "Recognised";
        } else if (unknown) {
            p.detail = "";
        } else if (can.indexOf(m) < 0 || ended === "unavailable" || ended === "locked") {
            p.tone = "off";
            p.detail = s.password ? "Not used"
                : ended === "locked" ? "Locked"
                : after_pin && m !== "pin" ? "After your PIN"
                : "Not available";
        } else if (ended === "wrong-pin" || ended === "not-recognised") {
            p.tone = "failed";
            p.detail = m === "pin" ? "Wrong PIN" : "Not recognised";
        } else {
            p.detail = m === "pin" ? "Type it" : m === "fingerprint" ? "Touch the reader" : "Look at the camera";
        }
        return p;
    });
}

// A line of pam_eggkeep that says that a finger and a face count only after the PIN.
var PIN_FIRST = /PIN (first|once)|started again/i;

// What stands above the field: PAM's question, but nothing for Eggkeep's own questions about the PIN, because the
// pictures say what to do and the field says that it takes the PIN. While the PIN is locked the field takes something
// else, so that is said.
function prompt(s) {
    // The field says "Password" itself.
    if (/^password:?\s*$/i.test(s.question || "")) return "";
    if (!eggkeepWaits(s)) return s.question || "";
    return s.question.indexOf("PIN") === 0 ? "" : "Your PIN is locked. Type your account password.";
}

// Which sensor recognised the person in the sign-in that runs: "fingerprint", "face" or "".
function recognised(s) {
    var a = s.attempt || {};
    if (a.result !== "success" || !eggkeepWaits(s) || s.password) return "";
    var o = a.outcomes || {};
    return o.fingerprint === "matched" ? "fingerprint" : o.face === "matched" ? "face" : "";
}

// Whether to send the empty answer now, as if the person had pressed Enter: a finger or a face was recognised. The PAM
// module asks the Agent itself whether that is so, so this decides nothing. A finger is always meant. A face is not:
// whoever has just signed out still sits in front of the camera, so it counts once somebody touched the computer
// (`present`).
function enterByItself(s, present) {
    var by = recognised(s);
    return by === "fingerprint" || (by === "face" && present);
}

// Whether a recognised face waits for a sign of the person (enterByItself).
function faceWaits(s) {
    return recognised(s) === "face" && s.present === false;
}

// How long after the login screen opened a movement of the mouse counts for nothing, in milliseconds: the hand that
// has just clicked "Log Out" is still moving.
var STILL_MOVING_MS = 3000;

// Whether the button for the account password is there: Eggkeep asks for the PIN, so the word would be taken.
function offerPassword(s) {
    return !s.password && eggkeepAsks(s);
}

// The initial of a name, for the picture.
function initial(name) {
    return name ? name.charAt(0).toUpperCase() : "?";
}
