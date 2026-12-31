# Eggkeep's pages in System Settings

This folder holds Eggkeep's pages in KDE's System Settings, where a person sees whether Eggkeep runs, sets or changes their PIN, adds a finger or their face, and chooses where each sign-in method works ([#322](https://github.com/Eggkeep/eggkeep/issues/322)). Eggkeep is a program that lets a person sign in on a Linux desktop with their face, a finger or a PIN; the *Agent* is its system service that runs those checks.

System Settings shows one entry, *Eggkeep*, in its *System* group. It opens a list of seven pages, as KDE's own *Touchscreen* does, and each page has one subject ([#786](https://github.com/Eggkeep/eggkeep/issues/786)):

| Page | What it is for |
| :-- | :-- |
| Overview | Whether Eggkeep runs, what needs attention, such as a TPM that no longer holds the PIN's key or a locked PIN with the minutes left, what is set up, and where each method may be used. The box at the top says the worst of it, and every line opens the page it is about |
| PIN | A first PIN with its rules, or **Change PIN…**, which opens the fields for it; *Unlock the PIN now* while it is locked after too many wrong tries; and *I forgot my PIN* |
| Fingerprint | Two hands on which the recorded fingers are green. A click on a finger records or deletes it, with one PIN for a round of changes; **Test a finger** stands in the box at the top |
| Face | Record and test the face; add another picture for a person who is not always recognised; delete the face |
| Passkeys | The passkeys that stay in this computer: the websites, and after the PIN the accounts. The part for passkeys a person can copy to another computer shows only where it is used |
| Where Each Method Works | A tick box for the PIN, the fingerprint and the face in each place (logging in, unlocking, administrator tasks, passkeys), with a padlock where the administrator decides. The row for administrator tasks holds for `sudo` and for KDE's password window. There is no box where one could change nothing: a passkey never takes the face, and only an administrator can allow it for administrator tasks. Changes wait until **Apply**, which asks for one PIN for all of them. A method this computer does not have has no box, and the policy keeps what it says about it |
| Login page | Eggkeep's own login screen on or off from the next start of the computer, its wallpaper, and the person's own picture. The first two are for everybody on the computer, so a small service asks for an administrator ([ADR-0039](https://github.com/Eggkeep/eggkeep-architecture/blob/main/adr/0039-login-page-in-system-settings.md)). This page works also while the Agent does not run, so that the earlier login screen can always be brought back |

Every page has the same order ([#911](https://github.com/Eggkeep/eggkeep/issues/911)). A box at the top says how things stand and holds the button that most people came for. Then comes what the person has, in a frame. Rare actions, such as starting over, and links to answers come last.

Where something may puzzle a person, such as a locked PIN or a second window in Chrome, a link opens the matching answer on the project's [page of questions and answers](https://eggkeep.github.io/questions.html) in their browser ([#833](https://github.com/Eggkeep/eggkeep/issues/833)). The page only names the answer. The [Agent Link](../eggkeep-plasma/) knows the address and asks the desktop to open it, because no page starts a program itself. When the desktop cannot, the page shows the address.

A line on the overview opens another page in the same way: the Agent Link sends the running System Settings one message on the person's own bus, and starts nothing. Where that does not work, as in `kcmshell6`, the page says which page to choose.

**State:** what the parts of the pages do is built and tested in the desktop test VM, when they were still on one long page. The pages are built and tested with a stand-in for the Agent.

The face is built and tested against a stand-in for the Agent, but not yet in the test VM with a camera (#323). Howdy is the program that recognises a face with an infrared camera. The page says whether the person's face is set up and lets them do three things:

- **Record** their face, after typing their PIN. The PIN proves that the person at the keyboard is the account's owner, so someone who finds the session unlocked cannot add their own face.
- **Test** it once. This signs nobody in.
- **Delete** it.

On a computer where the Agent cannot reach Howdy, the page says what is missing. It shows no camera picture, because Howdy offers none.

Two more parts are built and tested in the same way (#323):

- **The PIN is typed in Eggkeep's own window.** Only the page PIN and the set-up of the passkey file have a field for it. For every other change the page asks the Agent, which opens the small window that people know from passkeys ([ADR-0034](https://github.com/Eggkeep/eggkeep-architecture/blob/main/adr/0034-prompt-ui-program.md), amendment of 2026-12-29). So the question always looks the same, and System Settings does not see that PIN. If the window cannot open, nothing is changed and the page says so.
- **One PIN for a round.** On the pages Fingerprint and Face the first change asks for the PIN. After that the next ones need none, and a line on the page says so, until the person presses **Done**, a minute passes without a change, five minutes have passed since the PIN, or the screen locks. The Agent, Eggkeep's system service, decides it, and no page keeps the PIN.
- **Fingerprint.** The picture of the hands is the list: a recorded finger is green, the chosen one blue. Below it stands the chosen finger with **Record** or **Delete…**. After each recording it asks for one more touch, which shows whether Eggkeep recognises the finger; **Test a finger** does the same at any time. fprintd, the Linux service that reads fingerprint sensors, asks for several touches; the page shows each one as it happens ("Lift your finger and touch again"). Where the Agent cannot reach a fingerprint sensor, the page says what is missing: a reader, or fprintd.
- **I forgot my PIN.** Starting over deletes the PIN and every passkey kept in this computer's TPM, the chip that keeps the keys so that no program can copy them. Websites that use those passkeys will no longer recognise the computer. The fingers, the face and the settings stay, and work again once a new PIN is set. The page says this before it starts and asks the person to confirm. polkit, the Linux service that decides who may do a privileged action, then asks for the account password in its own window, so the page never sees the password. Afterwards the same page offers a new PIN.

One more part, **Passkeys you can copy**, sets up the file that holds the passkeys a person can take to another computer ([#704](https://github.com/Eggkeep/eggkeep/issues/704)). The file belongs to KeePassXC, a password manager, and has a password of its own. The part asks for the PIN and that password, for a new file twice, and the TPM then keeps the password. It shows only when a PIN is set and it is of use: a rule sends a website to KeePassXC, or the file is there already. It is tested against a stand-in for the Agent, not yet in the test VM. Eggkeep uses the file for the websites that the person's policy sends to KeePassXC; [Your passkey file](../../docs/passkey-file.md) explains the file.

## How it is built

A page in System Settings is a *KCM*, a KDE Configuration Module. System Settings loads every page as a plugin, a shared library, through KDE's plugin factory, and reads the page's QML (the language Plasma's screens are made of) only from inside that library. So each page has two parts:

- `kcm_eggkeep.cpp`: the plugin, compiled once per page. A class of a few lines that only registers the page, and KDE's `K_PLUGIN_CLASS_WITH_JSON`, which makes the plugin factory. It holds no logic, by decision: everything the page does is QML ([ADR-0028](https://github.com/Eggkeep/eggkeep-architecture/blob/main/adr/0028-plasma-agent-backend.md), amendments of 2026-11-29 and 2026-12-27; [spike 0450](https://github.com/Eggkeep/eggkeep-architecture/blob/main/spikes/0450-settings-page-kcm.md)).
- `ui/kcm_eggkeep.qml` and `ui/kcm_eggkeep_*.qml`, one file per page. `ui/Page.qml` is what they have in common: the way to the Agent, and the box at the top (`StateBox.qml`) that says in green, amber or red whether something works, needs the person, or does not work, and in grey that this computer does not have it or the person does not use it. That is no fault. The pages are made of sections, `WayRow.qml` (a line of the overview), `Frame.qml` (the frame around lines that belong together), `TaskRow.qml` (a line with one action), `StatusSection.qml`, `LockBanner.qml`, `LockSection.qml`, `PinSection.qml`, `ResetSection.qml`, `PasskeyFileSection.qml`, `FingerprintSection.qml` with `Hands.qml` and `FingerPrint.qml`, `FaceSection.qml` and `MethodsSection.qml` with its `PolicyTick.qml`, and `WhenBack.qml`, which has everything read again when the person comes back to the window. A page reaches the Agent only through the [Agent Link](../eggkeep-plasma/)'s `AgentLink` and `AgentSettings`, and starts no program: no `eggkeep-ctl`, no shell. A PIN goes to the Agent over its PIN socket, never as a D-Bus message.
- `ui/status.js`, `ui/pin.js`, `ui/reset.js`, `ui/passkeyfile.js`, `ui/fingers.js`, `ui/face.js` and `ui/methods.js`: what the sections decide, kept apart so that `tests/run.sh` can test it without a screen or an Agent: the words for each condition, the checks of a new PIN (the same as `eggkeep-ctl`'s), when the finger and face sections say that something is missing, the words for each touch and for how recording, testing, deleting and starting over ended, and the table with its padlocks. A change to where a method works writes only the person's own policy layer; the person can only take methods away, and the Agent refuses anything the defaults or the administrator do not allow.

Each page has a description, `kcm_eggkeep*.json`: its name, icon, search words and place in the list (`X-KDE-Weight`). The file's name is the page's id, so `systemsettings kcm_eggkeep_pin` opens the page PIN. `settings-eggkeep.desktop` makes the entry *Eggkeep* that the pages name as their category. `build-kcm.sh` builds them without CMake: Qt's `moc` writes the code Qt needs for the plugin class, `rcc` compiles the QML into the library, and `g++` links it. On Ubuntu 26.04:

```sh
sudo apt install g++ pkg-config qt6-base-dev qt6-base-dev-tools qt6-declarative-dev \
  libkf6kcmutils-dev libkf6coreaddons-dev
bash plasma/kcm/build-kcm.sh
# prints plasma/target/kcm; the plugins are plasma/target/kcm/plasma/kcms/systemsettings/kcm_eggkeep*.so
```

`tests/run.sh` runs the sections' tests with `qmltestrunner`. `tests/kcm-loads.sh` builds the pages and the Agent Link and checks, without a display, that `kcmshell6 --list` names each page, that no metadata states an `Id`, that each page names the category and is found by the words "Eggkeep", and that each opens and stays up. CI runs it in the `plasma` job. `scripts/prototype/install.sh --settings` installs the pages, their category and the Agent Link where System Settings finds them.
