# Security policy

## Verify a download

Get the disk image or the ZIP from [GitHub Releases](https://github.com/fabriziosalmi/metalcode/releases). Before you open it, compare its SHA-256 with the digest GitHub lists for that exact file in the release assets, all 64 characters, and delete the file if they differ:

```sh
shasum -a 256 MetalCode-1.151.0.3-darwin-arm64.dmg
```

After installing, check that Apple notarized the app. The command must report `accepted` and `source=Notarized Developer ID`; do not open the app if it does not:

```sh
spctl -a -vv /Applications/MetalCode.app
```

## Supported versions

Only the latest release gets security fixes. Update before you report: the app updates itself, and the newest build is on the [releases page](https://github.com/fabriziosalmi/metalcode/releases/latest).

## Report a vulnerability

Report it privately through GitHub: [Report a vulnerability](https://github.com/fabriziosalmi/metalcode/security/advisories/new). Do not open a public issue, pull request or discussion about it.

Include:

- the MetalCode version (MetalCode > About MetalCode) and the macOS version;
- what an attacker can do, and what they need first (a file or folder the user opens, an extension, a network position);
- the steps to reproduce it, with a minimal file, folder or extension if one is needed;
- the logs or crash report, if there is one.

You get an answer in the advisory. A fix is published with the advisory after a release contains it.

## Scope

In scope: MetalCode's own changes, its packaged app, signature and update feed, and the port's code in `native/` and `port/` as MetalCode ships it.

Reported elsewhere as well:

- A vulnerability that RSCode has too: report it to [RSCode](https://github.com/rokartur/rscode/security/advisories/new) as well, so the fix reaches both. If you are not sure, report it here and it will be passed on.
- A vulnerability in VS Code itself, which also affects VS Code 1.151.0: report it to Microsoft ([VS Code security policy](https://github.com/microsoft/vscode/security/policy)).
- A vulnerability in a third-party extension: report it to its author.
