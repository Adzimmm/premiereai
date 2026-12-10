#!/bin/zsh
# Update all of the editor's apps on this Mac to the newest version on GitHub, then build and install each one in
# /Applications: PremiereAI (this repo), VectorAI, WordAI and EffectAI, with the Agent panel and brain they share
# (adzim-agent). The repos sit side by side, as on Windows:
#   ~/Developer/filmcraft-adzim  vektorkraf-adzim  wordkraf-adzim  effectkraf-adzim  adzim-agent
# A repo that is missing is cloned (from the editor's own GitHub, branch adzim).
#   adzim/update-mac.sh [--only PremiereAI,EffectAI] [--skip-build]
set -e
HERE=${0:A:h:h}
BASE=${HERE:h}
OWNER=Adzimmm
ONLY=""; SKIP=()
while (( $# )); do
  case $1 in --only) ONLY=$2; shift;; --skip-build) SKIP=(--skip-build);; *) echo "unknown argument: $1"; exit 2;; esac; shift
done
# folder, GitHub repo, app name ("" = no app of its own)
REPOS=(adzim-agent adzim-agent ""
       filmcraft-adzim premiereai PremiereAI
       vektorkraf-adzim vectorai VectorAI
       wordkraf-adzim wordai WordAI
       effectkraf-adzim effectai EffectAI)

for dir repo app in $REPOS; do
  if [[ ! -d $BASE/$dir/.git ]]; then
    echo "==> cloning $repo into $BASE/$dir"
    git clone --branch adzim "https://github.com/$OWNER/$repo.git" "$BASE/$dir"
  else
    echo "==> updating $dir"
    git -C "$BASE/$dir" pull --ff-only
  fi
done

for dir repo app in $REPOS; do
  [[ -z $app ]] && continue
  [[ -n $ONLY && ",$ONLY," != *",$app,"* ]] && continue
  echo "==> building $app"
  zsh "$BASE/$dir/adzim/make_app.sh" $SKIP
done
echo "All done: the apps are in /Applications"
