# Build and test videscopy in a disposable Linux container. Nothing from this
# machine is mounted into it; the build cache lives in a Docker volume.
# Without this a missing docker.exe leaves no exit code and the script passes.
if (-not (Get-Command docker -ErrorAction SilentlyContinue)) {
    Write-Error 'Docker is not installed or not on PATH.'
    exit 1
}
$root = Split-Path -Parent $PSScriptRoot
docker build -t videscopy-test -f "$PSScriptRoot/Dockerfile" $root
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
docker run --rm --network none --cap-drop ALL --security-opt no-new-privileges `
    --tmpfs /small:size=8m,uid=1000 -e VIDESCOPY_SMALL_FS=/small `
    -v videscopy-target:/target videscopy-test
exit $LASTEXITCODE
