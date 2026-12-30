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

// Whether the person has passed a step without doing what it is for: a finger or the face.
function isSkipped(step, current, list, fingers, face) {
    return (step === "finger" || step === "face") && list.indexOf(current) > list.indexOf(step) && !isDone(step, current, true, fingers, face);
}

// What the last page says of each step that this computer offers: [{ step, name, done, words }]. What the computer lacks is
// not on it; System Settings says that on the page for it.
function summary(list, fingers, face) {
    return list.filter(function (step) { return step === "pin" || step === "finger" || step === "face"; }).map(function (step) {
        var done = isDone(step, "done", true, fingers, face);
        var words = step === "pin" ? "Works from now on" : !done ? "Skipped" : step === "face" ? "Recorded" : fingers.length === 1 ? "One finger" : fingers.length + " fingers";
        return { step: step, name: { pin: "PIN", finger: "Fingerprint", face: "Face" }[step], done: done, words: words };
    });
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

// Whether a first run opens the window: "yes" for a person who has no PIN, "no" for one who has, "wait"
// while that is not known.
function offer(reachable, hasPin) {
    if (!reachable || hasPin === null) return "wait";
    return hasPin ? "no" : "yes";
}
