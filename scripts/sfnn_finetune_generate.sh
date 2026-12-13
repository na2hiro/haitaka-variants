#!/bin/bash
# SFNN-taught self-play of one rule, exported as rows for scripts/sfnn_finetune.py.
#
# usage: scripts/sfnn_finetune_generate.sh <rule> <work dir> <name> <games> <seed> [jobs=8]
#   LEARN=   haitaka_learn built with the rule's feature (default target/release/haitaka_learn)
#   MODEL=   TuyouraOu11 micro dir with nn.bin and progress.bin (features are always
#            exported against it, the base of the fine-tune)
#   TEACHER= model dir that picks the moves (default MODEL; a previous fine-tune for
#            the second generation)
#
# Writes <work dir>/gen/<name>.{bin,json} and <work dir>/feat/<name>.sfeat. The records in
# r0/sfnn-finetune/ used val 1600 games seed 8888, s1 seed 1001 and s2 seed 2002.
set -eu
R=$1 W=$2 n=$3 games=$4 seed=$5 jobs=${6:-8}
LEARN=${LEARN:-target/release/haitaka_learn}
MODEL=${MODEL:?set MODEL to the TuyouraOu11 micro directory}
mkdir -p "$W/gen" "$W/feat"
[ -s "$W/gen/$n.bin" ] || "$LEARN" small-net-generate --games "$games" --nodes 10000 \
  --random-plies 8 --random-move-rate 0.05 --adjudicate-score 3000 --adjudicate-plies 4 \
  --max-plies 200 --seed "$seed" --jobs "$jobs" --sfnn-dir "${TEACHER:-$MODEL}" \
  --output "$W/gen/$n.bin" > "$W/gen/$n.log" 2>&1
"$LEARN" sfnn-export-features --input "$W/gen/$n.bin" --output "$W/feat/$n.sfeat" \
  --sfnn-dir "$MODEL" > "$W/feat/$n-export.log" 2>&1
echo "$R $n: $(python3 -c "import json,sys;d=json.load(open(sys.argv[1]));print(d['positions'],'positions')" "$W/gen/$n.json")"
