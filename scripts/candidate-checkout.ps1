function Assert-CandidateCheckout {
    $tracked = git status --porcelain --untracked-files=no
    if ($LASTEXITCODE -ne 0) { throw 'Could not verify the candidate checkout.' }
    if ($tracked) { throw 'Build and stage from a clean checkout of the candidate commit.' }

    $untracked = git ls-files --others --exclude-standard
    if ($LASTEXITCODE -ne 0) { throw 'Could not verify untracked candidate inputs.' }
    # Vite copies every file in public, including files Git normally ignores.
    # Treat ignored files under the production source paths and .env files
    # loaded by Vite as inputs. Generated bundles and local docs are outside them.
    $ignoredInputs = git ls-files --others -i --exclude-standard -- 'public' 'src' 'src-tauri/src' 'src-tauri/windows' 'src-tauri/.cargo' '.cargo' '.env' ':(glob).env.*'
    if ($LASTEXITCODE -ne 0) { throw 'Could not verify ignored candidate inputs.' }
    $extra = @($untracked | Where-Object { $_ -cne 'AGENTS.md' }) + @($ignoredInputs)
    if ($extra.Count) { throw "Remove or commit untracked build inputs before building or staging the candidate: $($extra -join ', ')." }
}
