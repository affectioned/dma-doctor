# Code signing (Windows) with SignPath

Unsigned executables have no reputation, so antivirus machine-learning models
judge them on behaviour alone. The single-file build (an exe that unpacks DLLs
and loads them) gets misclassified that way. An Authenticode signature ties every
release to a verified publisher, so reputation builds up across releases instead
of starting from zero for each new file hash.

Releases are signed through [SignPath](https://about.signpath.io). Open-source
projects can apply for a free certificate from the
[SignPath Foundation](https://signpath.org). The release workflow
(`.github/workflows/release.yml`) does this:

1. builds both Windows executables on a GitHub-hosted runner,
2. uploads them as a GitHub Actions artifact,
3. submits a signing request to SignPath, which verifies that the artifact came
   from this repository's workflow and waits for a human approval,
4. checks that the signatures are valid, and packages the signed executables.

Signing is skipped (releases stay unsigned) until `SIGNPATH_ENABLED` is set.

## One-time setup

1. **Apply** at <https://signpath.org/apply> for a free open-source subscription.
   Before you do, read the [terms](https://signpath.org/terms) carefully. In particular:
   - every team member needs MFA on GitHub and on SignPath;
   - the README must have a **Code signing policy** section (it does: see
     [README › Code signing policy](../README.md#code-signing-policy));
   - signed packages must not contain proprietary code. The release archives also
     ship the FTDI D3XX driver DLL, which is proprietary. Expect SignPath to ask about it.
   - SignPath excludes "hacking tools" and decides on eligibility case by case.
2. In SignPath, once approved:
   - connect the GitHub repository as a **trusted build system** (GitHub.com);
   - create the project (e.g. slug `dma-doctor`);
   - add an **artifact configuration** with the contents of
     [`.signpath/artifact-configuration.xml`](../.signpath/artifact-configuration.xml);
   - use the signing policy SignPath sets up (e.g. `release-signing`), with
     manual approval;
   - create an API token for a CI user that is allowed to submit signing requests.
   - once SignPath Foundation issues the certificate, add their required line to
     the README's Code signing policy section: "Free code signing provided by
     [SignPath.io](https://about.signpath.io), certificate by
     [SignPath Foundation](https://signpath.org)". Don't add it before then, since
     it would not be true yet.
3. In GitHub → *Settings → Secrets and variables → Actions*:

   | Kind | Name | Value |
   |---|---|---|
   | Secret | `SIGNPATH_API_TOKEN` | API token of the SignPath CI user |
   | Variable | `SIGNPATH_ORGANIZATION_ID` | SignPath organization ID (a GUID) |
   | Variable | `SIGNPATH_PROJECT_SLUG` | e.g. `dma-doctor` |
   | Variable | `SIGNPATH_SIGNING_POLICY_SLUG` | e.g. `release-signing` |
   | Variable | `SIGNPATH_ARTIFACT_CONFIGURATION` | slug of the artifact configuration |
   | Variable | `SIGNPATH_ENABLED` | `true` |

4. Release as usual: bump `version` in `Cargo.toml`, then push a tag `vX.Y.Z`
   (the workflow refuses a tag that doesn't match `Cargo.toml`). Approve the
   signing request in SignPath within an hour. Check a downloaded exe with
   *Properties → Digital Signatures* or `Get-AuthenticodeSignature .\dma-doctor.exe`.

## Reporting a false positive

Until releases are signed, and for each new release while reputation builds up,
report detections to Microsoft at <https://www.microsoft.com/wdsi/filesubmission>:

- Submit as **Software developer**, choose *Microsoft Defender Antivirus*, and
  select **Incorrectly detected as malware**.
- Upload the flagged exe (zipped), include the detection name, and link the
  release page and the source repository.
- Microsoft usually answers within a few days. After that, run
  `"%ProgramFiles%\Windows Defender\MpCmdRun.exe" -SignatureUpdate` and re-scan.
