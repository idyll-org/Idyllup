# Installs Idyll on Windows, from a release.
#
#   powershell -ExecutionPolicy Bypass -c "irm https://raw.githubusercontent.com/idyll-org/Idyllup/main/scripts/idyllup-init.ps1 | iex"
#
# (In a PowerShell window already, `irm <url> | iex` alone is enough.)
#
# The Windows twin of `idyllup-init.sh`: all this does is download `idyllup`
# for this machine, check it against the release's SHA256SUMS, and run
# `idyllup install`. idyllup does the rest: it copies itself into
# %USERPROFILE%\.idyll\bin, fetches the toolchain, and adds that directory to
# the user's PATH in the registry. It is the same program as
# `idyllup-<arch>.exe` on the release page.
#
# Options go to `idyllup install`. To pass them, run the script as a script
# block rather than through `iex`:
#
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/idyll-org/Idyllup/main/scripts/idyllup-init.ps1))) --bundle
#
# or save it and run `.\idyllup-init.ps1 --help`.
#
# `IDYLLUP_INIT_DIR`, where it is set, is a directory holding a release's
# files -- `idyllup-<arch>.exe` and `SHA256SUMS` -- to install from instead
# of downloading them: what CI sets to test this script before a release.
# `GITHUB_TOKEN`, where it is set, is sent with the downloads from GitHub, as
# `idyllup-init.sh` sends it.
#
# Everything runs inside the script block below and nothing calls `exit`:
# `irm | iex` runs this in the caller's own PowerShell, and an `exit` would
# close their window. A failure is said, and `$LASTEXITCODE` is set to 1.

& {
    $ErrorActionPreference = 'Stop'
    # Invoke-WebRequest's progress bar slows a download many times over in
    # Windows PowerShell 5.1.
    $ProgressPreference = 'SilentlyContinue'

    $Repo = 'idyll-org/Idyllup'

    function Fail([string] $message) {
        throw "error: $message"
    }

    function Show-Usage {
        @'
Downloads idyllup and runs `idyllup install`, which installs Idyll.

    idyllup-init.ps1 [options]

    --version <TAG>    a particular release of idyllup, not the newest
    --bundle [CHANNEL] every language and tool at once: idyll and
                       idyll-fmt, each tool from its language's release,
                       and those not yet published passed over. CHANNEL
                       is stable (the default) or nightly.
    --no-modify-path   leave the user's PATH in the registry alone
    --force            install again even if it is already here

Afterwards, idyllup manages the installation:

    idyllup update          bring the toolchain up to date
    idyllup show            what is installed, and where
    idyllup install nightly Idyll's nightly build
    idyllup install bundle  every language and tool at once
    idyllup tui             every tool, in a window
    idyllup uninstall

IDYLL_HOME overrides where everything goes.
'@
    }

    # The machine's own architecture, not the PowerShell's: an x64
    # PowerShell on an ARM64 Windows reports AMD64 in PROCESSOR_ARCHITECTURE.
    function Get-Arch {
        $arch = $null
        try {
            $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        } catch {
            # .NET Framework before 4.7.1 has no RuntimeInformation.
        }
        if (-not $arch) {
            $arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
        }
        switch ($arch.ToUpperInvariant()) {
            { $_ -in 'X64', 'AMD64' } { return 'x86_64' }
            'ARM64' { return 'aarch64' }
            default { Fail "no release build of idyllup for Windows on $arch" }
        }
    }

    function Get-Download([string] $url, [string] $out) {
        $headers = @{}
        # Sent to github.com only: Invoke-WebRequest drops it on the
        # redirect to the host the release's files are kept on.
        if ($env:GITHUB_TOKEN) { $headers['Authorization'] = "Bearer $env:GITHUB_TOKEN" }
        $params = @{ Uri = $url; OutFile = $out; Headers = $headers }
        # Windows PowerShell 5.1 parses the page with Internet Explorer
        # unless told not to; PowerShell 7 has no such switch, nor needs it.
        if ($PSVersionTable.PSVersion.Major -lt 6) { $params['UseBasicParsing'] = $true }
        Invoke-WebRequest @params
    }

    # Check that `$file` is the `$name` the release's `$sums` file names, by
    # its SHA-256, and stop if it is not.
    function Confirm-Checksum([string] $file, [string] $name, [string] $sums) {
        $want = $null
        foreach ($line in Get-Content -LiteralPath $sums) {
            $fields = $line.Trim() -split '\s+', 2
            if ($fields.Count -eq 2 -and ($fields[1] -ceq $name -or $fields[1] -ceq "*$name")) {
                $want = $fields[0].ToLowerInvariant()
                break
            }
        }
        if (-not $want) {
            Fail "the release's SHA256SUMS has no line for $name, so the download cannot be checked and is not run"
        }
        $got = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($got -ne $want) {
            Fail @"
$name does not match the release's checksum: it was cut short or changed on the way, and is not run.
       expected sha256 $want
       got      sha256 $got
"@
        }
        Write-Host "checked ${name}: sha256 $got"
    }

    $tmp = $null
    try {
        $version = 'latest'
        $bundle = $null
        $passThrough = @()
        # The script block's own arguments, kept: a block inside it has its own.
        $argv = @($args)
        $i = 0
        while ($i -lt $argv.Count) {
            $a = [string] $argv[$i]
            switch ($a) {
                '--version' {
                    if ($i + 1 -ge $argv.Count) { Fail '--version needs a tag, e.g. --version v0.2.0' }
                    $version = [string] $argv[$i + 1]
                    $i += 2
                }
                '--bundle' {
                    $bundle = @('bundle')
                    # A channel may follow: `--bundle nightly`.
                    if ($i + 1 -lt $argv.Count -and $argv[$i + 1] -in 'stable', 'nightly') {
                        $bundle += [string] $argv[$i + 1]
                        $i += 1
                    }
                    $i += 1
                }
                '--no-modify-path' { $passThrough += '--no-modify-path'; $i += 1 }
                '--force' { $passThrough += '--force'; $i += 1 }
                { $_ -in '--help', '-h' } { Show-Usage; $global:LASTEXITCODE = 0; return }
                default { Fail "unknown option: $a (try --help)" }
            }
        }
        if ($bundle -and $version -ne 'latest') {
            Fail "--bundle and --version $version both say which release: give one of them"
        }

        # TLS 1.2, which Windows PowerShell 5.1 does not always offer by itself
        # and GitHub requires.
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

        $asset = "idyllup-$(Get-Arch).exe"
        if ($version -eq 'latest') {
            $base = "https://github.com/$Repo/releases/latest/download"
        } else {
            $base = "https://github.com/$Repo/releases/download/$version"
            $passThrough = @('--version', $version) + $passThrough
        }

        $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("idyllup-init-" + [System.Guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Path $tmp | Out-Null
        $exe = Join-Path $tmp 'idyllup.exe'
        $sums = Join-Path $tmp 'SHA256SUMS'
        if ($env:IDYLLUP_INIT_DIR) {
            Write-Host "taking idyllup ($asset) from $env:IDYLLUP_INIT_DIR"
            foreach ($pair in @(@($asset, $exe), @('SHA256SUMS', $sums))) {
                $from = Join-Path $env:IDYLLUP_INIT_DIR $pair[0]
                if (-not (Test-Path -LiteralPath $from)) { Fail "$env:IDYLLUP_INIT_DIR holds no $($pair[0])" }
                Copy-Item -LiteralPath $from -Destination $pair[1]
            }
        } else {
            Write-Host "downloading idyllup ($asset)"
            try {
                Get-Download "$base/$asset" $exe
            } catch {
                Fail @"
could not download $base/$asset
       There may be no release build for this machine, or no release $version.
       ($($_.Exception.Message))
"@
            }
            try {
                Get-Download "$base/SHA256SUMS" $sums
            } catch {
                Fail "could not download the SHA256SUMS of the release, which the download is checked against: $base/SHA256SUMS"
            }
        }
        Confirm-Checksum $exe $asset $sums

        # An idyllup that did not know the bundle would read `install bundle`
        # as a release tagged `bundle`. Its help says whether it knows it.
        if ($bundle) {
            $help = & {
                # Windows PowerShell 5.1 turns a native command's stderr
                # into errors, which 'Stop' would throw.
                $ErrorActionPreference = 'Continue'
                (& $exe help 2>$null) -join "`n"
            }
            if ($help -notmatch 'install bundle') {
                Fail "--bundle needs an idyllup that knows the bundle, and the idyllup of this release does not. Take a newer one: --version <tag> --bundle"
            }
        }

        $installArgs = @('install') + @($bundle | Where-Object { $_ }) + $passThrough
        & $exe @installArgs
        if ($LASTEXITCODE -ne 0) {
            Fail "idyllup install did not finish (exit code $LASTEXITCODE)"
        }

        # The registry's PATH reaches new windows only. This one is given the
        # directory too, so `idyll` works here straight away.
        if ($passThrough -notcontains '--no-modify-path') {
            $idyllHome = if ($env:IDYLL_HOME) { $env:IDYLL_HOME } else { Join-Path $env:USERPROFILE '.idyll' }
            $bin = Join-Path $idyllHome 'bin'
            if (($env:Path -split ';') -notcontains $bin) {
                $env:Path = "$bin;$env:Path"
            }
        }
    } catch {
        Write-Host $_.Exception.Message -ForegroundColor Red
        $global:LASTEXITCODE = 1
        return
    } finally {
        if ($tmp) { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue }
    }
    $global:LASTEXITCODE = 0
} @args
