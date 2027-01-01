#!/usr/bin/env bash
# Prints the text of a release's page, for the tag given. It says the same as docs/testers.md, in short, and leads there.
#
#   scripts/ci/release-notes.sh eggkeep-v0.1.0-alpha.1
set -euo pipefail
tag="${1:?usage: release-notes.sh <tag>}"
version="${tag#eggkeep-v}"
[[ "$tag" == eggkeep-v* && "$version" =~ ^[0-9][0-9a-z.-]*$ ]] || { echo "release-notes: '$tag' is not a release tag" >&2; exit 1; }
repo=https://github.com/Eggkeep/eggkeep
cat <<EOF
Eggkeep signs you in to a Linux desktop with a PIN, a finger or your face, and to websites with passkeys.

**This is an early version for testers.** Nobody outside the project has audited it. Do not let it be the only way into an account that matters to you.

## Install

You need Ubuntu 26.04 or 24.04 with KDE Plasma on a computer with a TPM 2.0. **Read [the guide for testers]($repo/blob/$tag/docs/testers.md) first.** It says what to expect, what is not tested, and how to get in if something fails.

Download the file for your Ubuntu and \`SHA256SUMS\`, then, for Ubuntu 26.04:

\`\`\`sh
sha256sum --check --ignore-missing SHA256SUMS
tar -xf eggkeep-$version-ubuntu26.04.tar
sudo apt install ./eggkeep-$version-ubuntu26.04/*.deb
\`\`\`

Then restart and sign in with your account password. A window leads you through the PIN, a finger and your face.

## Files

| File | What it is |
| :-- | :-- |
| \`eggkeep-$version-ubuntu26.04.tar\`, \`…-ubuntu24.04.tar\` | The packages for that Ubuntu release |
| \`eggkeep-$version-source.tar.gz\` | The source of exactly this version |
| \`eggkeep-$version.cdx.json\` | The list of every library inside, in CycloneDX format |
| \`SHA256SUMS\` | The checksums of these files |

Every file was built and signed by GitHub from the public source. The checksum above shows only that your download is complete, not who made it. To check that too, you need GitHub's program \`gh\` in version 2.68 or newer. Ubuntu's own package is older; [get a newer one from GitHub](https://github.com/cli/cli/blob/trunk/docs/install_linux.md). Then:

\`\`\`sh
gh attestation verify eggkeep-$version-ubuntu26.04.tar --repo Eggkeep/eggkeep \\
  --signer-workflow Eggkeep/eggkeep/.github/workflows/release.yml \\
  --source-ref refs/tags/$tag --deny-self-hosted-runners
\`\`\`

## Tell us

Something does not work, or a sentence confused you: [open an issue]($repo/issues/new). A way to get in without permission: [report it privately]($repo/security/advisories/new), not in an issue.
EOF
