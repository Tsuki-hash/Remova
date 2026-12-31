$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/release-notes-policy.ps1"

function Test-CorrectedNotes {
    $tag = 'v1.2.3'
    $commit = 'a' * 40
    $asset = @{ id = 8; name = 'notes-test'; digest = 'sha256:' + ('c' * 64) }
    $before = @{ id = 1; tag_name = $tag; name = $tag; draft = $false; prerelease = $false; assets = @($asset); body = 'before' }
    $current = $before.Clone()
    $current.body = 'after'
    $approved = @{ name = $tag; prerelease = $false; body_sha256 = [Convert]::ToHexString(
        [Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes('after'))).ToLowerInvariant() }
    $hashes = @{ 'notes-test' = 'c' * 64 }
    Assert-CorrectedNotes $before $current $approved $tag $commit $commit $hashes
    foreach ($change in @(
        @{ body = 'before' }, @{ body = "after`n" }, @{ draft = $true }, @{ name = 'different' },
        @{ id = 2 }, @{ tag_name = 'v1.2.4' }, @{ prerelease = $true }, @{ assets = @() },
        @{ assets = @(@{ id = 9; name = $asset.name; digest = $asset.digest }) },
        @{ assets = @(@{ id = 8; name = $asset.name; digest = 'sha256:' + ('b' * 64) }) }
    )) {
        $bad = $current.Clone()
        foreach ($key in $change.Keys) { $bad[$key] = $change[$key] }
        try { Assert-CorrectedNotes $before $bad $approved $tag $commit $commit $hashes }
        catch { if ($_.Exception.Message -like 'Notes correction*') { continue }; throw }
        throw "Accepted changed $($change.Keys)"
    }
    try { Assert-CorrectedNotes $before $current $approved $tag $commit ('b' * 40) $hashes }
    catch { if ($_.Exception.Message -like 'Notes correction*') { return }; throw }
    throw 'Accepted changed tag commit'
}
Test-CorrectedNotes
Write-Host 'Verified corrected notes, exact body, publication identity, tag and attachments.'
