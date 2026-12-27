// What the setup wizard decides, apart from its window so that tests can check it: which steps there are,
// what the way on is called, and whether a first run has something to offer (#745). The words for the
// PIN, the fingers and the face are the settings page's own (pin.js, fingers.js, face.js).
.pragma library

// The steps in order. After the welcome the PIN comes first, because it is the root of trust (UX8). A finger and the face
// are there only where the Agent can reach a reader or Howdy; `fingers` and `face` are null otherwise.
function steps(fingers, face) {
    var list = ["welcome", "pin"];
    if (fingers !== null) list.push("finger");
    if (face !== null) list.push("face");
    list.push("done");
    return list;
}

// The step after `step`.
function after(step, list) {
    return list[Math.min(list.indexOf(step) + 1, list.length - 1)];
}

// The step before `step`: back as far as the welcome.
function before(step, list) {
    return list[Math.max(list.indexOf(step) - 1, 0)];
}

// What the list at the side calls a step.
function name(step) {
    return { welcome: "Welcome", pin: "Your PIN", finger: "Your fingerprint", face: "Your face", done: "Finished" }[step];
}

// Whether a step is behind the person: what it is for is there, or, at the welcome, they went on.
function isDone(step, current, hasPin, fingers, face) {
    switch (step) {
    case "welcome": return current !== "welcome";
    case "pin": return hasPin === true;
    case "finger": return fingers !== null && fingers.length > 0;
    case "face": return face === true;
    default: return false;
    }
}

// Whether the person may go straight to a step: anywhere with a PIN, else only to the welcome and the PIN.
function mayGoTo(step, hasPin, busy) {
    return !busy && (step === "welcome" || step === "pin" || hasPin === true);
}

// What the button that goes on says. "Skip" where the person leaves something out.
function onward(step, fingers, face) {
    if (step === "done") return "Done";
    if (step === "welcome") return "Let's start";
    if (step === "finger" && fingers !== null && fingers.length === 0) return "Skip";
    if (step === "face" && face === false) return "Skip";
    return "Next";
}

// Whether the person may go on: past the PIN only with one, and never while something is recorded.
function mayGoOn(step, hasPin, busy) {
    return !busy && (step !== "pin" || hasPin === true);
}

// Whether the PIN that was tried out is forgotten after a recording ended so: when it worked, and when the
// Agent did not take the PIN. After a finger that read badly the person tries again without typing it.
function endsProof(result) {
    return result === "recorded" || result.indexOf("failure: not-recognised") === 0 || result.indexOf("locked") >= 0;
}

// The words for a test of the PIN, from pinResult; empty when the last action was no test.
function testText(pinResult) {
    if (pinResult === "testing") return "Testing your PIN…";
    if (pinResult.indexOf("failure: not-recognised") === 0) return "That is not your PIN. Try again.";
    if (pinResult.indexOf("locked") === 0 || pinResult.indexOf("failure: locked") === 0) return "The PIN is locked after too many wrong tries. Try again later.";
    return ["", "right", "running", "success"].indexOf(pinResult) >= 0 ? "" : "Linux Hello did not answer. Your PIN is set all the same.";
}

// Whether a first run opens the window: "yes" for a person who has no PIN, "no" for one who has, "wait"
// while that is not known.
function offer(reachable, hasPin) {
    if (!reachable || hasPin === null) return "wait";
    return hasPin ? "no" : "yes";
}
