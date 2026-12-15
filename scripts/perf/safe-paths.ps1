<#
.SYNOPSIS
  Checks for the paths the elevated half of profile-cpu.ps1 runs or writes as administrator,
  shared with its caller so both sides refuse the same things.

.DESCRIPTION
  The elevated script writes its transcript and samply's trace into a folder the user chose,
  and runs a samply the user's PATH found. A junction or symbolic link in that folder's path
  could redirect an administrator's write, and a samply swapped after the check would run
  elevated. So the folder and each existing parent must be ordinary folders, samply must be
  an ordinary .exe, and the elevated side runs samply only if its SHA-256 still matches the
  one shown to the user.
#>

function Assert-NoReparsePath([string]$Path) {
    # The folder and every existing parent, up to the drive root.
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction Stop
    while ($item) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "refusing '$($item.FullName)': it is a junction or symbolic link"
        }
        $item = $item.Parent
    }
}

function Assert-NotReparseFile([string]$Path) {
    # A file the elevated side writes must not exist as a link to somewhere else.
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    if ($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "refusing '$Path': it is a junction or symbolic link"
    }
}

function Get-SamplyCheck([string]$Path) {
    # An absolute path to an ordinary .exe, and its SHA-256 (Get-FileHash can be missing on
    # Windows PowerShell when PowerShell 7 modules come first on PSModulePath).
    if (-not [IO.Path]::IsPathRooted($Path)) { throw "samply must be an absolute path: '$Path'" }
    if ([IO.Path]::GetExtension($Path) -ne '.exe') { throw "samply must be an .exe: '$Path'" }
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction Stop
    if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "refusing samply at '$Path': not an ordinary file"
    }
    $stream = [IO.File]::Open($item.FullName, 'Open', 'Read', 'Read')
    try { $hash = Get-StreamSha256 $stream } finally { $stream.Dispose() }
    [pscustomobject]@{ Path = $item.FullName; Sha256 = $hash }
}

function Get-StreamSha256([IO.Stream]$Stream) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { [BitConverter]::ToString($sha.ComputeHash($Stream)).Replace('-', '') } finally { $sha.Dispose() }
}

function Open-PinnedExe([string]$Path, [string]$Sha256) {
    # Opens samply for reading with only read sharing, so nothing can write, replace or delete
    # it while the handle is open, and checks its SHA-256 on that handle. Keep the handle open
    # until the process has started: Windows maps the image through a read-shared open.
    $check = Get-SamplyCheck $Path
    $stream = [IO.File]::Open($check.Path, 'Open', 'Read', 'Read')
    try {
        $actual = Get-StreamSha256 $stream
        if ($actual -ne $Sha256) { throw "samply at '$($check.Path)' changed: SHA-256 $actual, expected $Sha256" }
        $stream
    } catch {
        $stream.Dispose()
        throw
    }
}
