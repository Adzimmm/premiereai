#!/bin/zsh
# Update all of the editor's apps on this Mac to the newest version on GitHub, then build and install each one in
# /Applications: PremiereAI (this repo), VectorAI, WordAI, EffectAI, GridAI, PhotoAI and AudioAI, with the Agent panel and
# brain they share (adzim-agent). The repos sit side by side, as on Windows:
#   ~/Developer/filmcraft-adzim  vektorkraf-adzim  wordkraf-adzim  effectkraf-adzim  gridkraf-adzim
#   fotokraf-adzim  suarakraf-adzim  adzim-agent
# A repo that is missing is cloned (from the editor's own GitHub, branch adzim).
#   adzim/update-mac.sh [--only PremiereAI,EffectAI] [--skip-build] [--release TAG]
# --release TAG also zips each app built (<App>-macos-<arch>.zip) and uploads it to that GitHub release of premiereai,
# beside the Windows setup (needs the GitHub CLI, signed in: brew install gh && gh auth login).
set -e
HERE=${0:A:h:h}
BASE=${HERE:h}
OWNER=Adzimmm
ONLY=""; SKIP=(); TAG=""
while (( $# )); do
  case $1 in
    --only) ONLY=$2; shift;;
    --skip-build) SKIP=(--skip-build);;
    --release) TAG=$2; shift;;
    *) echo "unknown argument: $1"; exit 2;;
  esac; shift
done
if [[ -n $TAG ]]; then
  command -v gh >/dev/null || { echo "--release needs the GitHub CLI: brew install gh && gh auth login"; exit 1; }
  gh release view "$TAG" -R $OWNER/premiereai >/dev/null || { echo "no release $TAG in $OWNER/premiereai"; exit 1; }
fi
# folder, GitHub repo, app name ("-" = no app of its own; zsh drops empty words, so not "")
REPOS=(adzim-agent adzim-agent -
       filmcraft-adzim premiereai PremiereAI
       vektorkraf-adzim vectorai VectorAI
       wordkraf-adzim wordai WordAI
       effectkraf-adzim effectai EffectAI
       gridkraf-adzim gridai GridAI
       fotokraf-adzim photoai PhotoAI
       suarakraf-adzim audioai AudioAI)

for dir repo app in "${REPOS[@]}"; do
  if [[ ! -d $BASE/$dir/.git ]]; then
    echo "==> cloning $repo into $BASE/$dir"
    git clone --branch adzim "https://github.com/$OWNER/$repo.git" "$BASE/$dir"
  else
    echo "==> updating $dir"
    git -C "$BASE/$dir" pull --ff-only
  fi
done

BUILT=()
for dir repo app in "${REPOS[@]}"; do
  [[ $app == - ]] && continue
  [[ -n $ONLY && ",$ONLY," != *",$app,"* ]] && continue
  echo "==> building $app"
  zsh "$BASE/$dir/adzim/make_app.sh" "${SKIP[@]}"
  BUILT+=($app)
done
echo "Installed in /Applications: ${BUILT[*]}"

if [[ -n $TAG ]]; then
  ARCH=$(uname -m)   # arm64 on Apple silicon
  OUT=$(mktemp -d)
  for app in $BUILT; do
    zip="$OUT/$app-macos-$ARCH.zip"
    echo "==> uploading $app-macos-$ARCH.zip to $TAG"
    ditto -c -k --keepParent "/Applications/$app.app" "$zip"
    gh release upload "$TAG" "$zip" --clobber -R $OWNER/premiereai
  done
  rm -rf "$OUT"
  # the release notes: how to install the Mac apps, once
  NOTES=$(gh release view "$TAG" -R $OWNER/premiereai --json body -q .body)
  if [[ $NOTES != *"Install on a Mac"* ]]; then
    MAC="**Install on a Mac:** download the \`<App>-macos-$ARCH.zip\` you want, unzip it, move the app to /Applications, then right-click it and choose **Open** the first time (the apps are ad-hoc signed)."
    print -r -- "${NOTES/\#\# System requirements/$MAC

## System requirements}" > "$OUT.md"
    gh release edit "$TAG" -R $OWNER/premiereai --notes-file "$OUT.md"; rm -f "$OUT.md"
  fi
  gh release edit "$TAG" -R $OWNER/premiereai --title "$(gh release view "$TAG" -R $OWNER/premiereai --json name -q .name | sed 's/ (Windows)$//') (Windows and Mac)"
  echo "Done: the Mac apps are in release $TAG"
fi
