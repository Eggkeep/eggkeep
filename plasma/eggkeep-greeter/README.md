# The Eggkeep Greeter

The Eggkeep Greeter is Eggkeep's own login screen: the screen where a person picks their account, signs in with a PIN, a fingerprint or their face, and the desktop starts. Most login screens (SDDM on KDE Plasma, GDM on GNOME) answer the sign-in questions themselves and show at most one line of what Eggkeep says, so a person cannot see that Eggkeep asks for a PIN, that the PIN was wrong, or that Eggkeep is locked for 12 minutes. This greeter shows all of it. This page says what the greeter shows, how it is built, and how to install and test it.

**State:** built and tested in the desktop test VM of the workstation repository, with Eggkeep's PAM module, Plasma and Weston (see *Tests*). The package `eggkeep-greeter` ships it ([how to use it](../../docs/packages.md#use-the-login-screen)).

## How it fits together

The greeter works with *greetd*, a small login service. greetd runs PAM (Pluggable Authentication Modules, the Linux system that asks modules such as Eggkeep's `pam_eggkeep` whether a person may sign in) and starts the chosen desktop as that person. It leaves the screen to a separate program, the *greeter*, and talks to it over a socket: it passes each of PAM's questions and lines with its kind (a visible or a hidden question, an information line or an error line) and waits for the answer ([greetd-ipc(7)](https://man.archlinux.org/man/greetd-ipc.7.en)). Eggkeep writes only that greeter. Because greetd starts the desktop from its session file, the greeter starts Plasma, GNOME, Weston or any other installed desktop. The decision is [ADR-0016's amendment of 2026-11-21](https://github.com/Eggkeep/eggkeep-architecture/blob/main/adr/0016-prompt-hosts.md), and how it is built is [ADR-0028's amendment of 2026-11-22](https://github.com/Eggkeep/eggkeep-architecture/blob/main/adr/0028-plasma-agent-backend.md).

greetd runs the greeter under *cage*, a compositor that shows one program on the whole screen, as greetd's own user `_greetd`. Its configuration, `/etc/greetd/config.toml`, says so in one line. With the package that line is `command = "/usr/libexec/eggkeep/eggkeep-login-screen"`, a short script that gives cage the keyboard layout of the computer from `/etc/default/keyboard` and then runs `cage -s -- eggkeep-greeter`. Without it cage has an American keyboard, and an account password with other letters or signs could not be typed. The prototype's installer writes the `cage` line itself and still has that keyboard.

## What a person sees

Three pictures show the ways to sign in: the PIN, a finger and the face. One that cannot be used now is grey. After a restart, for example, only the PIN is lit, because the others count only once it was typed. The greeter learns this from the Agent, which tells the account of the login screen about the sign-in that runs, and from PAM's question where the Agent says nothing.

**A finger or a face signs in without Enter.** PAM can only wait for an answer, so when the Agent reports a match the greeter sends the empty answer that a person would give by pressing Enter. `pam_eggkeep` then asks the Agent itself whether there was a match, so the greeter decides nothing. A finger counts at once. A face counts only after a key, a click or a movement of the mouse, because somebody who has just signed out still sits in front of the camera and would be signed in again.

**The button "Sign in with password"** at the bottom left sends the word `password`, which a person can also type, and says that the passkeys stay locked then: the account password opens no unlock window ([ADR-0029](https://github.com/Eggkeep/eggkeep-architecture/blob/main/adr/0029-biometric-unlock-tpm-policy.md)). The same button goes back.

**The buttons "Restart" and "Shut down"** at the bottom right work without signing in, as on other login screens. The first press only asks, and the button then says "Press again" for five seconds, because somebody else may still be signed in and would lose what they have not saved. systemd-logind, the service that knows the sessions, does both; the greeter starts no program for it. A button is there only when logind says that it would do it.

**"Caps Lock is on."** stands above the field while the answer is hidden and Caps Lock is on, because a password would then be refused without a reason that anybody could see. The greeter learns it from the lamp of the key, which Linux shows as a file in `/sys/class/leds`, and looks five times a second. With a keyboard that has no such lamp it says nothing.

**For a screen reader** the screen names the person, the question, the ways to sign in, the buttons and the messages, and it announces each new message once. What is typed is never announced. Announcing needs Qt 6.8 or later: on Ubuntu 24.04, which has Qt 6.4, a message can be read but is not announced. No screen reader is started at the login screen yet ([#967](https://github.com/Eggkeep/eggkeep/issues/967)).

**The keyboard layout** stands at the bottom left while an answer is typed, for example "Keyboard: DK", because a hidden answer does not show that its letters are other ones. The computer's layouts are in `/etc/default/keyboard`. When there are several, the line below says which keys change them, such as Alt+Shift, which the login screen sets when the computer has set none. Qt does not say which layout is in use, so the start script asks for the Scroll Lock lamp to be lit while another than the first is (the option `grp_led:scroll`), and the greeter reads that lamp. It cannot tell the second from the third, and then names both: "Keyboard: DK or DE". After the sign-in the desktop has its own settings.

**The person's picture** is the one that KDE's page *Users* sets. Ubuntu's service for accounts keeps it in `/var/lib/AccountsService/icons`. Without one the first letter of the name is shown.

**Size and colours.** Every size follows the height and width of the screen, because cage enlarges nothing: on a laptop with many small pixels fixed sizes gave letters of less than two millimetres. The colours stand in one place in `Greeter.qml`, and a test measures that text has a contrast of at least 4.5 to its ground, and pictures, borders and the field at least 3, as the [Web Content Accessibility Guidelines](https://www.w3.org/TR/WCAG21/#contrast-minimum) ask. They are fixed, because nobody has signed in yet whose colour scheme could be asked.

**The logo's line,** "Your secret never leaves the nest", is about the key that the PIN opens. It is made in the computer's security chip (the TPM) and never leaves it. Passkeys that a person chose to make copyable are not in the chip.

**A wallpaper** that an administrator chose on the page *Login page* in System Settings is in `/var/lib/eggkeep-login-screen/wallpaper`. The greeter draws it a little darker, so that the white text can be read. A file that is no picture is left out, and the plain colour stays.

The greeter has three parts:

| Part | What it does |
| :-- | :-- |
| `src/main.rs`, the program `eggkeep-greeter` | Starts Qt and opens the window `Main.qml`. It holds no logic and no `unsafe` code. |
| `qml/`, the window | `Main.qml` wires the screen to greetd and to the Eggkeep Agent; `Greeter.qml` is the screen; `greeter.js` works out the cards, the ring and the next step from greetd's state, and holds the greeter's own wording. |
| The `Greetd` and `AgentLink` objects of the [Agent Link](../eggkeep-plasma/) plugin | Speak greetd's protocol and ask the Eggkeep Agent, the system service that runs the methods, whether it runs. QML can do neither by itself. |

The coloured cards come from the shared [Auth Prompt](../auth-prompt/) module. Neither the greeter nor its plugin starts a program: greetd starts the desktop after the greeter closes ([ADR-0026](https://github.com/Eggkeep/eggkeep-architecture/blob/main/adr/0026-clients-reach-the-agent-directly.md)).

## What it shows

The picture below shows the greeter in the twelve states of the login board D of the [UI proposals](https://github.com/Eggkeep/eggkeep-architecture/blob/main/notes/ui-proposals-2026-11.md), drawn from a fake greetd. Read it left to right, top to bottom: the question, a finger or face being checked, success, a wrong PIN, not recognised, a lockout, Eggkeep not running, a condition before sign-in, and a line after sign-in with another desktop.

![The Eggkeep Greeter in twelve states, from the PIN question to starting GNOME](demo/states.png)

What to notice: the question above the field is PAM's own text, a red card is an error line from PAM and a blue card an information line, and the ring around the picture turns red after an error and green on success.

The greeter follows a few rules:

- **The sign-in starts at once.** When the window opens, the sign-in of the first person starts, so Eggkeep can run the fingerprint and the face before anything is typed.
- **The field shows only while PAM asks.** While Eggkeep waits for a finger, PAM asks nothing, and the screen shows the information line instead.
- **After a refused answer, the next attempt starts at once.** A refusal without an answer, as on a lockout, waits for the person to press "Try again", so the greeter does not loop.
- **Eggkeep not running is a warning.** The greeter asks the Agent (`Ping`) when it opens and every five seconds while there is no answer, and then says that the account password is needed.
- **Starting the desktop waits a moment,** so that "Starting Plasma (Wayland)…" and a line PAM sent after the sign-in, such as a PIN that expires soon, can be read.

The desktop menu at the bottom lists the session files in `/usr/share/wayland-sessions` and `/usr/share/xsessions`. A desktop of the X window system is offered only when `startx` is installed, because it needs an X server, and is started through it. With more than one account, small pictures above the large one choose the person.

## Install

```sh
scripts/prototype/install.sh --greeter
```

builds the greeter and the plugin, installs them (`/usr/bin/eggkeep-greeter`, the QML modules in `/usr/lib/eggkeep/qml`, the window in `/usr/share/eggkeep/greeter`), sets greetd's command and adds Eggkeep to `/etc/pam.d/login`, which greetd's PAM file includes. It needs greetd, cage and Qt 6 and names the Ubuntu packages if one is missing. [docs/prototype.md](../../docs/prototype.md) has the details, and `scripts/prototype/uninstall.sh` undoes it.

## Tests

```sh
plasma/eggkeep-greeter/tests/run.sh
```

first checks that the window's QML and JavaScript start no program and open nothing (`tests/starts-no-program.sh`), then runs the Qt Quick tests in `tests/tst_greeter.qml` without a screen: what the greeter shows in each of the twelve states, and what it asks greetd to do (answer, start again, start the desktop). It needs `qt6-declarative-dev-tools`, `qml6-module-qttest` and `qml6-module-qtquick-controls` on Ubuntu; CI runs it in the `plasma` job. The Rust tests of the protocol run with `cargo test` in `plasma/`.

```sh
QT_QPA_PLATFORM=offscreen python3 plasma/eggkeep-greeter/demo/render.py states.png
```

draws the picture above; it needs PySide6 (`python3-pyside6.qtquick`).

In the desktop test VM, with the real greetd, cage, Agent and PAM module, the greeter showed the question, a wrong PIN, a lockout, Eggkeep not running and a cleared TPM, and started Plasma and Weston. The states with a finger or a face (2 and 5) need a sensor and a camera, which the VM does not have, and the PIN-expiry line (9) needs a PIN rule that expires; those three are tested with the fake greetd only.
