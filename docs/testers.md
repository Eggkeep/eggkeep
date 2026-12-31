---
type: guide
subject: Trying an alpha release of Eggkeep, for testers
artifact: guide
status: active
owner: "@atterdag"
concepts: [release, testing, packaging]
tags: [guide, release, testing]
sources: ["../GOVERNANCE.md", "../SECURITY.md", "packages.md", "passkey-file.md", "https://github.com/Eggkeep/eggkeep/issues/969"]
date: 2026-12-31
---

# Trying an alpha of Eggkeep

This guide is for someone who wants to try a release of Eggkeep on their own computer and tell us what does not work. Eggkeep signs you in to a Linux desktop with a PIN, a finger or your face, and lets you sign in to websites with passkeys, keys that replace passwords. After reading you can install an alpha, set it up, find a way in when something fails, report it, and remove everything again.

## Read this first

An *alpha* is an early version for people who expect faults.

- **Nobody outside the project has audited it.** Do not let it be the only way into an account that matters to you.
- **Use a computer that you can do without for an hour.** Eggkeep changes how you sign in. Your account password keeps working everywhere, and [the way out](#if-you-cannot-sign-in) is below. Read that part before you install.
- **Give every website a second way in** before you rely on a passkey there. Passkeys kept in the security chip of this computer cannot be copied. They are lost when you reset Eggkeep, clear the chip or lose the computer.
- **An update to the next alpha keeps your PIN and your passkeys.** That is the intention and it is tested, but not promised until version 1.0.

## What you need

| | |
| :-- | :-- |
| **System** | Ubuntu 26.04 or 24.04 with KDE Plasma, such as Kubuntu, on a 64-bit Intel or AMD processor |
| **Security chip** | A TPM 2.0. `ls /dev/tpmrm0` must show it. Without it nothing can be set up. Many computers have one that is turned off in the firmware settings |
| **For a finger** | A fingerprint reader that Ubuntu knows. `fprintd-list "$USER"` names it once the package `fprintd` is installed |
| **In a virtual machine** | For passkeys, the kernel module `uhid`, with which Eggkeep makes a security key in software. Ubuntu 24.04's small kernel for virtual machines comes without it, and then no website finds a passkey. `modinfo uhid` says whether you have it. If not: `sudo apt install "linux-modules-extra-$(uname -r)"`, then restart. A later kernel update needs the same again |
| **For your face** | An infrared camera, as laptops made for Windows Hello have, and the program Howdy. [How to install it](packages.md#use-your-face) |

Ubuntu 24.04 gets less: no pages in System Settings, because they need Plasma 6, and KDE's window for administrator tasks takes the account password only.

## Install

1. **Download** two files from the [releases page](https://github.com/Eggkeep/eggkeep/releases): the one with your Ubuntu version in its name, such as `eggkeep-0.1.0-alpha.1-ubuntu26.04.tar`, and `SHA256SUMS`.
2. **Check them,** in the folder that you downloaded them to. This finds a damaged download:

   ```sh
   sha256sum --check --ignore-missing SHA256SUMS
   ```

   It must say `OK`. This does not show who made the file. To see that it was really made by this project from its public source, follow [Verifying a release](../SECURITY.md#verifying-a-release). That needs `gh`, GitHub's command-line program, in version 2.49 or newer; the one in Ubuntu 24.04 and 26.04 is too old, and the page says where to get a newer one.
3. **Unpack and install.** `apt` also fetches a few packages from Ubuntu, so you need a network connection. Use the names of the version that you downloaded:

   ```sh
   tar -xf eggkeep-0.1.0-alpha.1-ubuntu26.04.tar
   sudo apt install ./eggkeep-0.1.0-alpha.1-ubuntu26.04/*.deb
   ```

4. **Answer the questions.** The first box asks where to use Eggkeep; all places are ticked. The second offers Eggkeep's own login screen, and yes is marked. If you have Google Chrome, a third asks whether Chrome should leave new passkeys to Eggkeep.
5. **Restart, and sign in with your account password,** because there is no PIN yet. A window then leads you through the PIN, a finger and your face.

## What to try

These are the things we would like to hear about most, because they depend on the computer:

- After a restart: sign in with the PIN. A finger and your face count only after that.
- Sign out, and sign in with a finger or your face.
- Restart and shut down from the login screen. The buttons are at the bottom right, and each asks you to press again.
- Lock the screen and open it, also after the computer has slept.
- `sudo -k; sudo true` in a terminal, with the PIN and with a finger.
- Make a passkey on [webauthn.io](https://webauthn.io) and sign in with it, then on a website that you use. If the browser asks what kind of passkey, choose the security key.
- On Ubuntu 26.04: System Settings, *Eggkeep*, every page.

## What is not tested, or known not to work

- **Hardware:** Eggkeep has run on one real laptop so far. Every other computer, reader, camera and security chip is new.
- **Other desktops** than KDE Plasma. The PIN works in `sudo`. The lock screens of GNOME and others were not tried.
- **Ubuntu 24.04** on a real computer. It was tried in virtual machines only.
- **Eggkeep's own login screen** does not show whether Caps Lock is on ([#966](https://github.com/Eggkeep/eggkeep/issues/966)) and has no screen reader ([#967](https://github.com/Eggkeep/eggkeep/issues/967)). If it recognises your face, any movement of the mouse signs you in, also one towards *Shut down*. SDDM, Kubuntu's login screen, stays possible.
- **KDE Wallet** stays closed after a sign-in with the PIN, a finger or your face, and asks for your password when a program needs it.
- **Websites that accept only a built-in authenticator** do not offer Eggkeep, because it looks to them like a security key ([why](../README.md#websites-see-eggkeep-as-a-security-key)).
- **Accounts from a company directory** sign in with their password only.
- **A photograph of you** may fool the face recognition; nobody has tested that. So a passkey never accepts a face alone.

## If you cannot sign in

Your account password is never taken away. How to use it depends on where you are:

- **At SDDM:** type it as always.
- **At Eggkeep's own login screen:** press **Sign in with password** at the bottom left.
- **At the lock screen and in `sudo`:** type the word `password`, press Enter, and then type your password.
- **If the screen itself does not work:** press Ctrl+Alt+F3. A text console opens. Type your user name, then your PIN, or the word `password` and then your password.

From the text console you can bring the old login screen back and restart:

```sh
sudo eggkeep-greetd disable
sudo reboot
```

Or take Eggkeep off entirely, as the next part says.

## Remove it

```sh
sudo apt remove eggkeep
```

This removes all the packages, takes Eggkeep out of every sign-in file and brings your old login screen back. Your PIN record and passkeys stay on the disk in case you install it again. To delete them **for good** as well:

```sh
sudo apt purge 'eggkeep*' libpam-eggkeep
```

A [file with portable passkeys](passkey-file.md) is yours and stays. So do the few programs that `apt` fetched from Ubuntu with Eggkeep, such as `greetd`. `sudo apt autoremove` takes away those that nothing else needs, and shows you the list before it does.

## Report a problem

- **Something does not work, or you did not understand it:** open an [issue](https://github.com/Eggkeep/eggkeep/issues/new). A sentence that confused you is worth a report too.
- **A way to get in without permission,** or anything else that could harm people who use Eggkeep: do not open an issue. [Report it privately](../SECURITY.md#reporting-a-vulnerability).

An issue is public. Say what you did, what you expected and what happened, and add what these commands print:

```sh
dpkg-query -W eggkeep
lsb_release -ds
eggkeep-ctl status
sudo journalctl -b --no-pager -u 'eggkeep*' | tail -n 50
```

**Read the output before you post it.** The log holds the name of your computer and may name your account and websites. It never holds a PIN, a password or a key. Take out what you do not want others to see.
