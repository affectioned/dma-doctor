# Code signing (Windows)

Unsigned executables have no reputation, so antivirus machine-learning models
judge them on behaviour alone. The single-file build (an exe that unpacks DLLs
and loads them) gets misclassified that way. An Authenticode signature with a
timestamp ties every release to a verified publisher. Reputation then builds up
across releases instead of starting from zero for each new file hash.

The release workflow (`.github/workflows/release.yml`) signs both Windows
executables with **Azure Trusted Signing** whenever it is enabled. It never
blocks a release if signing is not configured.

## One-time setup

1. Create an Azure *Trusted Signing* account and a **Public Trust** certificate
   profile. This requires identity validation of the person or organisation
   (Azure portal → Trusted Signing).
2. Create an app registration (service principal) and give it the
   **Trusted Signing Certificate Profile Signer** role on the signing account.
3. In the GitHub repo → *Settings → Secrets and variables → Actions*:

   | Kind | Name | Value |
   |---|---|---|
   | Secret | `AZURE_TENANT_ID` | Directory (tenant) ID |
   | Secret | `AZURE_CLIENT_ID` | App registration client ID |
   | Secret | `AZURE_CLIENT_SECRET` | App registration client secret |
   | Variable | `AZURE_SIGNING_ENDPOINT` | e.g. `https://weu.codesigning.azure.net/` |
   | Variable | `AZURE_SIGNING_ACCOUNT` | Trusted Signing account name |
   | Variable | `AZURE_SIGNING_PROFILE` | Certificate profile name |
   | Variable | `SIGNING_ENABLED` | `true` |

4. Push a new `v*` tag. The *Sign Windows executables* step now runs. Check a
   downloaded exe with *Properties → Digital Signatures*, or run
   `Get-AuthenticodeSignature .\dma-doctor.exe`.

Alternatives: [SignPath Foundation](https://signpath.org/) offers free signing
to qualifying open-source projects, and a regular OV code-signing certificate
works with `signtool` in the same place in the workflow.

## Reporting a false positive

Report each new release to Microsoft at
<https://www.microsoft.com/wdsi/filesubmission>:

- Submit as **Software developer**, choose *Microsoft Defender Antivirus*, and
  select **Incorrectly detected as malware**.
- Upload the flagged exe (zipped), include the detection name, and link the
  release page and source repository.
- Microsoft usually answers within a few days. After that, run
  `"%ProgramFiles%\Windows Defender\MpCmdRun.exe" -SignatureUpdate` and re-scan.
