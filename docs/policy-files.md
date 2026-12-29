---
type: guide
subject: How an administrator sets rules for everybody on a computer with policy files, and checks them before placing them
artifact: guide
status: draft
owner: "@atterdag"
concepts: [policy, administrator, fail-closed]
tags: [guide, policy]
sources: ["architecture/policy-semantics.md", "../policy/policy.example.toml", "../crates/linuxhello-ctl/src/policy/check.rs", "../crates/linuxhello-agent/src/policy/load.rs"]
date: 2026-12-29
---

# Rules for everybody on a computer

This guide is for the administrator of a computer with Linux Hello. A *policy file* is a small text file with rules that hold for every person on that computer: how long a PIN must be, whether a finger or the face counts, where passkeys are kept. After reading it you can write such a file, check it, place it safely and take it away again.

You need no policy file. Without one, Linux Hello uses its built-in rules, which are listed in [Policy semantics](architecture/policy-semantics.md#built-in-defaults).

**One mistake in a file has a large effect.** If Linux Hello cannot read a policy file, it does not guess what you meant. It then takes only the PIN from everybody on that computer, no finger and no face, until the file is repaired or removed. The account password still works. So check a file before you place it.

## Write a file

A policy file is in TOML, a simple format of `key = value` lines under headings in square brackets. This one asks for a PIN of at least eight characters:

```toml
[pin]
min_length = 8
```

A longer example comes with the package `linuxhello`, in `/usr/share/doc/linuxhello/policy.example.toml`. [Policy semantics](architecture/policy-semantics.md#schema) lists every key and its range. Write only the keys you want to set; the others keep their built-in value.

**In a virtual machine** you may need a policy file before anybody can set a PIN. Linux Hello keeps its keys in the Trusted Platform Module (TPM), a security chip, and many virtual machines have one that is only software. By default no new PIN is set there; `linuxhello-ctl status` then says so. To allow it, for a test machine for example, write:

```toml
[methods]
require_hardware_tpm = false
```

Keys are then only as safe as the computer that runs the virtual machine. [Policy semantics](architecture/policy-semantics.md#built-in-defaults) says which software TPMs are recognised.

## Check it

```sh
linuxhello-ctl policy check my-rules.toml
```

The command needs no `sudo`, changes nothing, and also works on a computer where Linux Hello is not running. It says `Good` and exits with code 0, or names the file and what is wrong and exits with code 1. For a misspelt key it shows the line.

If the computer already has policy files, name them too: `linuxhello-ctl policy check my-rules.toml /etc/linuxhello/policy.d/*.toml`. The command then also finds rules that are each fine but contradict each other, and a situation in which nobody could sign in with Linux Hello because it asks for more methods than it allows.

## Place it

Policy files lie in `/etc/linuxhello/policy.d/`, which the package creates. Linux Hello reads every file there whose name ends in `.toml`. Copy the file under another ending first and rename it then, so that Linux Hello never reads a file that is only half written:

```sh
sudo install -o root -g root -m 644 my-rules.toml /etc/linuxhello/policy.d/50-my-rules.new
sudo mv /etc/linuxhello/policy.d/50-my-rules.new /etc/linuxhello/policy.d/50-my-rules.toml
```

The files, the directory and `/etc/linuxhello` must belong to root, and nobody else may be able to write to them. Linux Hello does not trust them otherwise, and again takes only the PIN. The new rules hold from the next sign-in on, without a restart. Rules about how a PIN must look count when somebody sets or changes a PIN; a PIN that is already set keeps working. Two rules are read only when Linux Hello starts: `lockout_attempts` and `lockout_minutes`, which say when wrong PINs lock the PIN and for how long. After changing one of them, run `sudo systemctl restart linuxhello-agent` or restart the computer.

To see that Linux Hello accepts the files where they are now, run `sudo linuxhello-ctl doctor`. To undo the rules, delete the file.

## See which rules hold

```sh
linuxhello-ctl policy effective
sudo linuxhello-ctl policy effective --user anna
```

The first command prints the rules that hold for you, one per line, and marks the ones an administrator set. It asks the running Linux Hello. The second reads the files and shows the rules for the account `anna`, also when Linux Hello is not running. Both say when a file could not be read and only the PIN works. Only the second says which file it is.

**For tools that watch many computers,** `--json` prints the same as one JSON object:

| Command | What the object holds |
| :-- | :-- |
| `linuxhello-ctl policy effective --json` | `uid`, `pin_only` (true when only the PIN works because of a faulty file), `reason`, and `settings`: a list with `key`, `value` and `managed` (true when an administrator set it) |
| `linuxhello-ctl status --json` | `conditions`: what needs attention, a list with `code`, `severity` and `sentence`. The list is empty when nothing does |
| `sudo linuxhello-ctl doctor --json` | `conditions` for the whole computer, with `scope`, `detail` and `fix` as well. The exit code is 1 when the list holds anything |

All of them also hold `format`, which is 1. The number goes up when a change could break a tool that reads the output. Read the `code`, not the `sentence`: sentences can be reworded.

## Which rule wins

- **Yours wins over a person's own settings,** in both directions. If somebody chose a PIN of at least twelve characters for themselves and your file says eight, eight holds for them. A key that you do not set stays theirs, and they can only make the built-in rule stricter.
- **Between two of your files the stricter value wins,** whatever their names. If both list methods for the same situation, such as `sudo`, only the methods in both lists are allowed.
- **The PIN is always allowed.** No file can take it away.

Removing the package `linuxhello` leaves your files in `/etc/linuxhello/policy.d/`.
