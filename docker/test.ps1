# Build and test videcopy in a disposable Linux container. Nothing from this
# machine is mounted into it; the build cache lives in a Docker volume.
$root = Split-Path -Parent $PSScriptRoot
docker build -t videcopy-test -f "$PSScriptRoot/Dockerfile" $root
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
docker run --rm --network none --cap-drop ALL --security-opt no-new-privileges `
    --tmpfs /small:size=8m,uid=1000 -e VIDECOPY_SMALL_FS=/small `
    -v videcopy-target:/target videcopy-test
exit $LASTEXITCODE
