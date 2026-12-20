# Security Policy

## Supported versions

Security fixes are made against the latest release and `main`. Older releases are not backported.

## Reporting a vulnerability

Report privately through GitHub's security advisories:
https://github.com/skuza-oss/vodka/security/advisories/new

Do not open a public issue for a vulnerability, and do not include exploit details, proof-of-concept binaries or user data in a public issue.

Please include:

- the affected version (`VODKA version` / `VODKA-BUILD-ID`) or commit, and whether you run it on Windows, Linux/Proton or native Linux;
- the component: `crates/…`, the launcher, `bin/` scripts, CI or a downloaded artifact;
- what an attacker can do with it (code execution, file read/write, privilege, spoofing), and from what input;
- steps to reproduce, or the smallest file/config/cache that triggers it.

This is a volunteer project, so acknowledgement and fixes are best effort and without a guaranteed response time. If you plan to publish, please leave at least 90 days after the fix has been released.

## Scope

In scope:

- the runtime crates (`crates/…`), the launcher (`launcher/`) and its Updater;
- scripts shipped with a release (`bin/`, `linux/`) and CI/issue automation under `.github/`;
- downloaded artifacts: DLLs, shader/pipeline caches, seeds and the DLL search/load paths;
- anything that parses attacker-controlled input — saves, settings/INI files, profiles, shader sources, pipeline caches, logs.

Out of scope:

- bugs in Grand Theft Auto VI itself or its game data;
- bugs in the GPU driver, Mesa/RADV, Proton, Wine or vkd3d-proton (report those upstream);
- third-party mods loaded by the game;
- anything that only works because the user changed their own machine, disabled a security feature or ran a command someone sent them.

## Untrusted commands in issues and comments

Bots reply to issues here with fake fixes that ask you to open PowerShell (or a terminal) and paste a command that downloads and runs a hidden script (see issue #97). This project will never ask you to run a command from an issue comment or reply, and never needs you to disable antivirus or add exclusions.

Do not run commands posted by anyone you do not recognise as a maintainer (the accounts listed under the repository's contributors). If you already ran one: disconnect the machine from the network, run a full offline antivirus scan, and change passwords from a different device.

Reports of such comments are welcome in a new issue; maintainers should delete the comment, block the account and pin the warning.
