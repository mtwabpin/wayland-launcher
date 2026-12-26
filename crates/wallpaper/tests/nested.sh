#!/usr/bin/env bash
# Checks the wallpaper in the headless test compositor, never in the real session. One line per case: ok or FAIL, and the numbers.
# Each section runs in its own test compositor, three at a time, or as many as AT_ONCE says.
#   cargo build -p launcher-wallpaper --all-targets && crates/wallpaper/tests/nested.sh [section ...]
here=$(dirname "$(readlink -f "$0")") root=$(readlink -f "$here/../../..")
bin=${BIN:-${CARGO_TARGET_DIR:-$root/target}/debug} wall=$bin/launcher-wallpaper
if [[ -z ${INSIDE:-} ]]; then
  [[ -x $wall && -x $bin/examples/testwin ]] || { echo "build it first, see above"; exit 1; }
  sections=(${@:-pause hidden monitors late shaders android reload battery idle restore crashes logout dark heavy change once play follow colours search desktop full pointer provider values kept again page})
  tmp=$(mktemp -d) bad=0
  export BIN=$bin INSIDE=1 root here
  printf '%s\n' "${sections[@]}" | xargs -P "${AT_ONCE:-3}" -I{} bash -c '"$root/tools/nested" -t 60 -c "$here/nested.toml" -- "$here/nested.sh" {} > "'"$tmp"'/{}" 2>&1; echo $? > "'"$tmp"'/{}.code"'
  for s in "${sections[@]}"; do cat "$tmp/$s"; [[ $(cat "$tmp/$s.code") == 0 ]] || bad=$((bad + 1)); done
  echo "== $(cat "$tmp"/* | grep -c '^ok ') ok, $(cat "$tmp"/* | grep -c '^FAIL ') failed, $bad of ${#sections[@]} sections with a problem"
  exit $((bad > 0))
fi
fails=0 out=HEADLESS-1 supply=$HOME/supply state=$XDG_STATE_HOME/launcher/wallpaper.json shaders=$XDG_DATA_HOME/launcher/shaders
mkdir -p "$supply/AC" "$supply/BAT" "$shaders"
echo Mains > "$supply/AC/type"; echo 1 > "$supply/AC/online"; echo Battery > "$supply/BAT/type"; echo Full > "$supply/BAT/status"; echo 90 > "$supply/BAT/capacity"
# So light that the numbers don't depend on how fast the graphics card happens to run.
printf '// @fps 60\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(fract(p / resolution + 0.1 * time), dark, 1); }\n' > "$shaders/light.frag"
start() { "$wall" run --seconds 55 --power-supply "$supply" "$@" <&0 2>> "$HOME/log" & pid=$!; for _ in {1..100}; do "$wall" status > /dev/null 2>&1 && return; sleep 0.05; done; echo "FAIL  doesn't start: $(cat "$HOME/log")"; exit 1; }
stop() { "$wall" quit; wait $pid; }
get() { "$wall" status | jq -r "$1"; }
# check NAME CONDITION TEXT
check() { if [[ -n $2 ]] && awk "BEGIN{exit !($2)}"; then printf 'ok    %-52s %s\n' "$1" "$3"; else printf 'FAIL  %-52s %s   (%s)\n' "$1" "$3" "$2"; fails=$((fails + 1)); fi; }
yes() { check "$1" "$(get "if $2 then 1 else 0 end")" "$(get "$3")"; }
cpu() { cat /proc/$pid/task/*/schedstat | awk '{s+=$1} END{print s/1e6}'; }
gpu() { cat /proc/$pid/fdinfo/* 2>/dev/null | awk '/drm-client-id/{id=$2} /drm-engine-gfx:/ && !seen[id]++ {s+=$2} END{print s/1e6}'; }
# sample SECONDS [MONITOR]: n frames, and milliseconds of processor and graphics card for each second
sample() { local c g; sleep 0.3; get . > /dev/null; c=$(cpu) g=$(gpu); sleep "$1"; n=$(get "[.screens[]|select(.output==\"${2:-$out}\")|.frames/.seconds*$1|round][0]")
  cpu=$(echo "$(cpu) $c $1" | awk '{printf "%.1f",($1-$2)/$3}') gpu=$(echo "$(gpu) $g $1" | awk '{printf "%.1f",($1-$2)/$3}'); }
still() { sample 1.5; check "$1" "$n == 0 && $cpu < 3 && $gpu < 1" "$n frames in 1.5 s, CPU $cpu ms/s, GPU $gpu ms/s"; }
# Another program can hold everything up for a moment, so it has five seconds to show one good one. Too many frames are never right.
moving() { local i; for i in {1..5}; do sample 1 "${4:-$out}"; ((n >= ${2:-27})) && break; done; check "$1" "$n >= ${2:-27} && $n <= ${3:-32}" "$n frames in second $i, CPU $cpu ms/s, GPU $gpu ms/s"; }
# Settled is also a compositor that hasn't heard of the window yet, so first wait for that.
window() { "$bin/examples/testwin" --seconds 50 "$@" & win=$!; for _ in {1..100}; do umbriel windows | grep -q testwin && break; sleep 0.05; done; umbriel settle; }
close_window() { kill $win; wait $win 2>/dev/null; umbriel settle; }
light() { "$wall" power --max-fps 30 --idle 0; "$wall" set light; sleep 1; }
picture() { grim -o "${2:-$out}" "$HOME/$1.png"; [[ -n ${KEEP:-} ]] && cp "$HOME/$1.png" "$KEEP/"; }
# differs A B: how much two pictures differ, 0 to 1
differs() { magick compare -metric MAE "$HOME/$1.png" "$HOME/$2.png" null: 2>&1 | sed 's/.*(\(.*\))/\1/'; }
# The launcher without its window. say LINE: tells it something, and waits for what it says to that
launcher() { export PATH=$bin:$PATH; mkfifo "$HOME/in"; "$bin/examples/provider" < "$HOME/in" > "$HOME/said" 2>&1 & who=$!; exec 3> "$HOME/in"; }
say() { local before; before=$(wc -l < "$HOME/said"); echo "$1" >&3; for _ in {1..400}; do [[ $(wc -l < "$HOME/said") -gt $before ]] && break; sleep 0.05; done; sleep 0.1; tail -n +$((before + 1)) "$HOME/said"; }
until_is() { local v; for _ in {1..100}; do v=$(get "$2" 2> /dev/null); [[ $v == true ]] && break; sleep 0.1; done; check "$1" "$([[ $v == true ]] && echo 1 || echo 0)" "$(get "$3" 2>&1 | tr -d '\n ')"; }
# on_page NAME PATTERN: waits until the newest version of a card says this
on_page() { local card=${2%%:*} l; for _ in {1..80}; do l=$(grep "^$card:" "$HOME/said" 2> /dev/null | tail -1); grep -q -- "$2" <<< "$l" && break; sleep 0.1; done; check "$1" "$(grep -c -- "$2" <<< "$l")" "$(cut -c1-150 <<< "$l")"; }
# The theme with the colours of the wallpaper: as it is now, whether it becomes so, and what it has to be: of NAME.png or a SHADER, 0 for the dark one
theme() { say colours; }; is() { local t; for _ in {1..100}; do t=$(theme); grep -q -- "$2" <<< "$t" && break; sleep 0.1; done; check "$1" "$(grep -c -- "$2" <<< "$t")" "$t"; }
made() { "$wall" colours "{\"shader\":\"$1\"}" | jq -r ".[$2]|[.bg,.accent]|@tsv" | awk '{printf "%06x %06x\n",$1,$2}'; }; of() { made "photo:$HOME/$1.png" "$2"; }

umbriel msg cheatsheet-close
case $1 in
pause)
echo "== first start, size, pauses"
start; sleep 0.3; yes "nothing chosen: no surface" '.screens[0].shader == null' '.screens|length'
light; yes "one pixel for each of the monitor's at 1.25" '.screens[0]|(.buffer==[1920,1080] and .logical==[1536,864] and .scale==1.25)' '.screens[0]|"\(.logical) at \(.scale) is \(.buffer)"'
moving "moves at the limit"
"$wall" pause --why panel; "$wall" pause --why locked; still "paused for two reasons"; a=$(get '.screens[0].time')
"$wall" resume --why panel; still "one of them is left"; "$wall" resume --why locked; sleep 0.1; b=$(get '.screens[0].time')
check "goes on without a jump" "$b - $a > 0 && $b - $a < 0.3" "animation time $a to $b"; moving "moves again"
"$wall" pause; "$wall" set koi; sleep 1.2; yes "another shader shows although it is paused" '.screens[0].shader=="koi"' '.screens[0].shader'; still "and stands still"
yes "two processes can't run at once" "$("$wall" run 2>&1 | grep -c 'already running') == 1" '"second one ends"'
stop ;;

hidden)
echo "== hidden by a window"
start; light
for px in opaque promised; do window --state fullscreen --pixels $px; still "full screen, $px pixels"; close_window; done
window --state maximized; umbriel msg window-toggle-maximize-to-edges; umbriel settle; still "maximized to the edges"
a=$(get '.screens[0].time'); umbriel msg workspace-next; umbriel settle; b=$(get '.screens[0].time'); moving "window on another workspace"
check "no jump after being hidden" "$b - $a < 1" "animation time $a to $b"
umbriel msg workspace-previous; umbriel settle; close_window; moving "window closed"; stop ;;

monitors)
echo "== monitors come and go"
start; light; umbriel msg dpms-off; still "power off"; umbriel msg dpms-on; moving "power on again"
umbriel output-create VIRT-1 1280x720@60; sleep 1.2; yes "an added one gets the wallpaper" '[.screens[]|[.shader,.buffer]]==[["light",[1920,1080]],["light",[1280,720]]]' '.screens|map("\(.output) \(.buffer)")|join(", ")'; moving "and moves" 27 32 VIRT-1
"$wall" set mountains --output VIRT-1; "$wall" set koi --output VIRT-1 --param speed=0.5; yes "one shader for one monitor" '[.screens[].shader]==["light","koi"]' '.screens|map("\(.output) \(.shader)")|join(", ")'
e=$("$wall" set koi --output DP-9 2>&1); check "unknown monitor" "$(grep -c 'only HEADLESS-1, VIRT-1' <<< "$e")" "$e"
umbriel output-destroy VIRT-1; sleep 0.4; yes "a removed one is forgotten" '[.screens[].output]==["HEADLESS-1"]' '.screens|map(.output)|join(", ")'
umbriel output-create VIRT-1 1280x720@60; sleep 1.2; yes "its choice is still known" '[.screens[].shader]==["light","koi"]' '.screens|map("\(.output) \(.shader) \(.params)")|join(", ")'
"$wall" off --output VIRT-1; sleep 0.3; yes "off on one" '[.screens[].shader]==["light",null]' '.screens|map("\(.output) \(.shader)")|join(", ")'
wlr-randr --output VIRT-1 --transform 90; "$wall" set contour --output VIRT-1; sleep 0.8; yes "turned" '.screens[1].buffer==[720,1280]' '.screens[1].buffer'
wlr-randr --output $out --scale 2; sleep 0.8; yes "another scale" '.screens[0]|(.logical==[960,540] and .buffer==[1920,1080])' '.screens[0]|"\(.logical) at \(.scale) is \(.buffer)"'
umbriel msg output-disable VIRT-1; umbriel msg output-disable $out; sleep 0.4; yes "no monitor at all" '.screens==[]' '.screens|length'
umbriel msg output-enable $out; sleep 1; moving "one is back"; stop ;;

late)
echo "== monitors come and go while a shader isn't ready"
mkdir -p "$(dirname "$state")"
# The number makes it another shader, so that the driver doesn't have it already.
slow() { { cat "$root/crates/shader/shaders/earth.frag"; echo "float unused() { return $1.0; }"; } > "$shaders/mine.frag"; echo '{"all":{"shader":"mine"}}' > "$state"; }
both='.screens|map("\(.output) \(.shader) instead: \(.instead)")|join(", ")'
slow 1; start; umbriel output-create VIRT-1 1280x720@60
# Ours may stand in only for a moment: the driver compiles one after the other, so ours can have to wait for the large one.
until_is "one more while it compiles" '[.screens[]|[.shader,.instead]]|length==2 and all(.!=["mine",false])' "$both"; check "it counts once" "$(jq .unproven.mine "$state") == 1" "$(jq -c .unproven "$state")"
until_is "then their own on both" '[.screens[]|[.shader,.instead]]==[["mine",false],["mine",false]] and .error==null' "$both"; sleep 0.7; picture own VIRT-1
check "a picture on the new one" "$(magick "$HOME/own.png" -format '%k' info:) > 50" "$(magick "$HOME/own.png" -format '%k' info:) colours"; stop
slow 2; start; until_is "it compiles again, for both" '[.screens[]|[.shader,.instead]]|length==2 and all(.!=["mine",false])' "$both"; umbriel output-destroy VIRT-1
until_is "one is gone meanwhile" '[.screens[].output]==["HEADLESS-1"]' "$both"; until_is "then their own on the other" '[.screens[]|[.shader,.instead]]==[["mine",false]] and .error==null' "$both"; stop
echo 'void mainImage(out vec4 c, in vec2 p) { c = nothing; }' > "$shaders/mine.frag"; echo '{"all":{"shader":"mine"}}' > "$state"
start; until_is "a broken one: ours" '[.screens[].instead]==[true]' "$both"; umbriel output-create VIRT-1 1280x720@60; until_is "also on one more" '[.screens[].instead]==[true,true]' "$both"
umbriel output-destroy VIRT-1; until_is "that one is gone" '[.screens[]|[.output,.instead]]==[["HEADLESS-1",true]]' "$both"; sleep 0.5; picture ours
check "still a picture on the other" "$(magick "$HOME/ours.png" -format '%k' info:) > 50" "$(magick "$HOME/ours.png" -format '%k' info:) colours"
umbriel output-create VIRT-1 1280x720@60; until_is "and there again" '[.screens[].instead]==[true,true]' "$both"
echo 'void mainImage(out vec4 c, in vec2 p) { c = vec4(0, 1, 0, 1); }' > "$shaders/mine.frag"; "$wall" set mine; until_is "repaired and chosen again: their own" '[.screens[].instead]==[false,false] and .error==null' "$both"; stop ;;

shaders)
echo "== shaders and settings"
start; light
printf '// @name Broken\n// @fps 30\nvoid main1() {}\nvoid mainImage(out vec4 color, in vec2 p) {\n  color = vec4(p / resolution, nothere, 1.0);\n}\n' > "$HOME/bad.frag"
e=$("$wall" set "$HOME/bad.frag" 2>&1); check "an error names the line" "$(grep -c 'bad.frag:5:' <<< "$e")" "$(tr '\n' ' ' <<< "$e" | cut -c1-120)"
yes "and the old one stays" '.screens[0].shader=="light"' '.screens[0].shader'; moving "and keeps moving"; check "nothing else is remembered" "$(jq -r 'if .all.shader=="light" and (.unproven|keys|map(test("bad"))|any|not) then 1 else 0 end' "$state")" "$(jq -c '[.all.shader,.unproven]' "$state")"
e=$("$wall" set nosuch 2>&1); check "unknown name" "$(grep -c nosuch <<< "$e")" "$e"
"$wall" set color:#204060; sleep 1; picture color; check "a plain colour" "$(magick "$HOME/color.png" -format '%[fx:int(255*p{99,99}.r)==32&&int(255*p{99,99}.b)==96]' info:)" "$(magick "$HOME/color.png" -format '%[pixel:p{99,99}]' info:)"; still "draws once, then stops"
"$wall" set windows; sleep 1.2; still "a still scene stops"; picture w1; "$wall" set windows --param d1=0 --param d2=0 --param d3=0; sleep 0.3; picture w2; check "a parameter changes the picture at once" "$(differs w1 w2) > 0.0005" "differs by $(differs w1 w2)"; still "and stops again"
"$wall" set black-hole --param disc=5; "$wall" set contour; "$wall" power --max-fps 60 --idle 0; sleep 1; moving "@fps 10 wins over a limit of 60" 9 11
magick -size 1200x300 gradient:orange-navy "$HOME/photo.png"; "$wall" set "photo:$HOME/photo.png"; sleep 1.2; picture photo; picture_ok=$(magick "$HOME/photo.png" -format '%k' info:); check "a photo" "$picture_ok > 100" "$picture_ok colours"; still "a photo stands still"
echo '{"do":"dance"}' > /dev/null; for m in '{"do":"dance"}' 'x' '{"do":"set"}' "$(head -c 100000 /dev/zero | tr '\0' x)"; do e=$("$wall" send "$m" 2>&1) && echo "FAIL  accepted ${m:0:20}"; done; yes "bad messages do no harm" '.screens|length==1' '.screens|length'
stop ;;

android)
echo "== a shader in Android's language"
f=$shaders/strip.agsl
cat > "$f" <<'AGSL'
// @name Strip
// @param patch 0..10 = 1 Its height, with a name that is taken in our language @follow battery
// @animated
// @fps 20
uniform shader content;
uniform float2 resolution;
uniform float time, patch, battery;
half4 main(float2 p) {
  half4 page = content.eval(p);
  return p.y < patch * 20 ? half4(battery, 0, fract(time), 1) : page.rgb1;
}
AGSL
start; "$wall" power --max-fps 60 --idle 0; "$wall" set strip; sleep 1; moving "it moves as fast as it says" 19 21; picture strip
at() { magick "$HOME/$1.png" -format "%[fx:round(255*p{9,$2}.r)]" info:; }
check "its strip is at the top, as high as the battery is full" "$(at strip 5) >= 228 && $(at strip 175) >= 228 && $(at strip 185) < 100" "red at 5, 175 and 185: $(at strip 5) $(at strip 175) $(at strip 185)"
"$wall" set strip --param patch=2; sleep 0.5; picture low; check "a setting" "$(at low 35) >= 228 && $(at low 45) < 100" "red at 35 and 45: $(at low 35) $(at low 45)"
sed -i 's/fract(time)/nothere/' "$f"; until_is "a mistake is reported with its line"  '.error|test("strip:10:.*nothere") and test("half4\\(battery, 0, nothere, 1\\)")' '.error|gsub("\n"; " ")'
printf 'half4 main(float2 p) {\n  while (true) {}\n  return half4(0, 1, 0, 1);\n}\n' > "$HOME/endless.agsl"; "$wall" set "$HOME/endless.agsl"; sleep 1; picture endless
check "a loop without an end, given by its path" "$(magick "$HOME/endless.png" -format '%[fx:p{9,9}.g==1]' info:)" "$(magick "$HOME/endless.png" -format '%[pixel:p{9,9}]' info:)"
printf '// @text\nhalf4 main(float2 p) { return half4(1); }\n' > "$HOME/text.agsl"; e=$("$wall" set "$HOME/text.agsl" 2>&1); check "one that needs text behind it" "$(grep -c 'text on the page behind' <<< "$e")" "$e"
yes "and the old one stays" '.screens[0].shader|test("endless")' '.screens[0].shader'
"$wall" export "$HOME/endless.agsl" -o "$HOME/image.png" --size 64x64 > /dev/null; check "an image of it" "$(magick "$HOME/image.png" -format '%[fx:w==64&&p{9,9}.g==1]' info:)" "$(magick "$HOME/image.png" -format '%wx%h %[pixel:p{9,9}]' info:)"
stop ;;

reload)
echo "== files are read again when saved"
f=$shaders/mine.frag; start; "$wall" power --idle 0 --max-fps 60
printf '// @param red 0.0..1.0 = 1.0 Red\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(red, 0, 0, 1); }\n' > "$f"; "$wall" set mine; sleep 1; picture a
printf 'void mainImage(out vec4 c, in vec2 p) { c = vec4(0, 1, 0, 1); }\n' > "$f"; sleep 1.5; picture b; check "a saved file shows at once" "$(magick "$HOME/a.png" "$HOME/b.png" -append -format '%[fx:p{9,9}.r==1&&p{9,1000}.r==1&&p{9,1090}.g==1]' info:)" "$(magick "$HOME/a.png" -format '%[pixel:p{9,9}]' info:) to $(magick "$HOME/b.png" -format '%[pixel:p{9,9}]' info:)"
printf 'void mainImage(out vec4 c, in vec2 p) { c = vec4(0, 1, 0; }\n' > "$f"; until_is "a mistake is reported" '.error|test("mine: line 1:")' '.error'; picture c; check "and the picture stays" "$(differs b c) == 0" "differs by $(differs b c)"
printf 'void mainImage(out vec4 c, in vec2 p) { c = vec4(0, 0, 1, 1); }\n' > "$f.new"; mv "$f.new" "$f"; sleep 1.5; picture d; check "repaired, with a rename as editors do" "$(magick "$HOME/d.png" -format '%[fx:p{9,9}.b==1]' info:)" "$(magick "$HOME/d.png" -format '%[pixel:p{9,9}]' info:)"
yes "and the error is gone" '.error==null' '.error'; stop ;;

battery)
echo "== mains and battery (looks every 10 s)"
start; light; moving "on mains"
echo 0 > "$supply/AC/online"; echo Discharging > "$supply/BAT/status"; sleep 10.5; still "still on battery"
"$wall" power --battery slow --max-fps 30 --idle 0; moving "slow on battery" 14 16
"$wall" power --battery full --max-fps 30 --idle 0; moving "as always on battery"
"$wall" power --battery still --max-fps 30 --idle 0; echo 1 > "$supply/AC/online"; sleep 10.5; moving "back on mains"
stop; check "the settings are kept" "$(jq -r 'if .power=={"max_fps":30,"battery":"still","idle":0} then 1 else 0 end' "$state")" "$(jq -c .power "$state")" ;;

idle)
echo "== idle"
start; "$wall" set light; "$wall" power --max-fps 30 --idle 1; sleep 1.5; still "nobody there"; yes "says so" '.idle' '.idle'
wtype -k Shift_L; sleep 0.1; yes "a key wakes it" '.idle|not' '.idle'; "$wall" power --max-fps 30 --idle 0; sleep 1.5; moving "switched off"; stop ;;

restore)
echo "== after a restart"
start; "$wall" power --idle 0 --max-fps 30; "$wall" set koi --param koi=0; sleep 0.5; stop; check "a clean end" "$(jq -r 'if .unproven=={} then 1 else 0 end' "$state")" "unproven $(jq -c .unproven "$state")"
start; sleep 1; yes "the same wallpaper and settings" '.screens[0]|(.shader=="koi" and .params.koi==0)' '.screens[0]|"\(.shader) \(.params)"'
for i in 1 2; do "$wall" set mountains & sleep 0.15; kill -9 $pid; wait $pid 2>/dev/null; jq '.all.shader="mountains"|.unproven.mountains='$i "$state" > "$state.x"; mv "$state.x" "$state"; [[ $i == 1 ]] && { start; sleep 0.5; yes "one crash: tried again" '.screens[0].shader=="mountains" and (.screens[0].instead|not)' '.screens[0].shader'; }; done 2> /dev/null
start; sleep 1; yes "two crashes: stays off, and says why" '.screens[0].instead and (.error|test("took the wallpaper down twice"))' .error
"$wall" set mountains; sleep 1; yes "until the user wants it again" '.screens[0].instead|not' '.screens[0].shader'; stop
printf 'void mainImage(out vec4 c, in vec2 p) { c = nothing; }\n' > "$shaders/mine.frag"; echo '{"all":{"shader":"mine"}}' > "$state"
start; until_is "a file that doesn't work any more: one of ours, and why" '.screens[0].instead and (.error|test("mine:1:"))' .error; sleep 0.7; picture ours
check "it is a picture" "$(magick "$HOME/ours.png" -format '%k' info:) > 50" "$(magick "$HOME/ours.png" -format '%k' info:) colours"
check "the choice is kept" "$(jq -r 'if .all.shader=="mine" then 1 else 0 end' "$state")" "$(jq -c .all "$state")"
launcher; sleep 1; echo open >&3; sleep 1; l=$(say log); check "the launcher says so" "$(grep -c 'another one is on for now.*mine:1:' <<< "$l")" "$l"; exec 3>&-; stop
cp "$root/crates/shader/shaders/earth.frag" "$shaders/mine.frag"; echo '{"all":{"shader":"mine"}}' > "$state"
start; until_is "a slow one: ours meanwhile" '.screens[0].instead and .error==null' '.screens[0]|[.shader,.instead]'; until_is "then their own" '.screens[0].instead==false' '.screens[0]|[.shader,.instead]'; stop
echo '{"all"' > "$state"; start; yes "a broken file is no reason to fail, and it says so" '(.screens|length==1) and (.error|test("wallpaper-damaged"))' .error; "$wall" set light; stop
check "and it is still there" "$(cat "$(dirname "$state")"/wallpaper-damaged-*.json 2>&1 | grep -c '^{"all"$')" "$(ls "$(dirname "$state")" | tr '\n' ' ')"
echo '{"all":{"shader":"light"},"theme":{"name":"old","light":false,"bg":1118481}}' > "$state"; start; sleep 0.5; yes "a theme with fewer colours is no broken file" '.screens[0].shader=="light" and .error==null' '[.screens[0].shader,.error]|tojson'; stop ;;

crashes)
echo "== which wallpapers stay off after a crash"
crash() { kill -9 $pid; wait $pid 2> /dev/null; }
is_on='([.screens[].instead]|any|not) and .error==null' what='[.screens[].shader,.error]|tojson'
unproven() { check "$1" "$(jq "if .unproven==$2 then 1 else 0 end" "$state")" "$(jq -c .unproven "$state")"; }
start; "$wall" power --idle 0 --max-fps 30; "$wall" set light; crash; unproven "a crash in the first two seconds is counted" '{"light":1}'
start; sleep 3; unproven "two good seconds take back one, and not the one before" '{"light":1}'; crash; start; sleep 3; unproven "a crash after them isn't counted" '{"light":1}'; stop; unproven "with a clean end: forgotten" '{}'; start; sleep 0.5; yes "so it is still on" "$is_on" "$what"
crash; start; sleep 0.5; crash; start; sleep 0.5; yes "two crashes in a row: off" '.screens[0].instead and (.error|test("twice"))' "$what"
stop; start; sleep 0.5; yes "a clean end doesn't change that" '.screens[0].instead' "$what"; "$wall" set light; sleep 0.5; yes "but the user can" "$is_on" "$what"
magick -size 300x200 xc:orange "$HOME/a.png"; magick -size 300x200 xc:navy "$HOME/b.png"; umbriel output-create VIRT-1 1280x720@60; sleep 0.5
"$wall" set rain --output $out --photo "$HOME/a.png"; "$wall" set rain --output VIRT-1 --photo "$HOME/b.png"; sleep 2.5
for n in 1 2; do stop; start; sleep 2.5; yes "one shader, two photos, two monitors: start $n" "([.screens[].shader]==[\"rain\",\"rain\"]) and $is_on" "$what"; done
f=$shaders/mine.frag; new() { printf 'void mainImage(out vec4 c, in vec2 p) { c = vec4(0, %s, 0, 1); }\n' "$1" > "$f"; }; new 0.1; "$wall" set mine
for n in 2 3 4; do sleep 0.3; new 0.$n; done; sleep 0.5; umbriel output-destroy VIRT-1; sleep 2.5; yes "saved three times in a second" "$is_on" "$what"; stop; start; sleep 0.5; yes "and after a restart" "$is_on" "$what"; stop
start --after-reset <<< '{"mine":2}'; sleep 0.5; yes "after a reset the numbers of the process before count" '.screens[0].instead and (.error|test("twice"))' "$what"; stop
start --after-reset <<< '{"mine":2,"contour":2}'; sleep 0.5; yes "even the one that stands in stays off" '.screens[0]|.instead and (.animated|not)' '.screens[0]|[.instead,.animated]|tojson'
"$wall" set light; stop; echo "no shader" > "$shaders/light.frag"; start; until_is "until the user chooses any wallpaper" '.screens[0]|.instead and .animated' '.screens[0]|[.instead,.animated]|tojson'; stop ;;

logout)
echo "== logging out"
# Each login has a compositor of its own. It ends under the wallpaper, and that has to notice it and be gone before the next one starts.
export STATE=$XDG_STATE_HOME FILES=$XDG_DATA_HOME ON_FOR
mkdir -p "$STATE"; login() { : > "$STATE/pid"; ON_FOR=$2 "$root/tools/nested" -t 20 -c "$here/nested.toml" -- "$here/nested.sh" login "$1" > "$HOME/login" 2>&1; grep -E '^(ok|FAIL) ' "$HOME/login" || { echo "FAIL  no login: $(tail -3 "$HOME/login")"; fails=$((fails + 1)); }
  fails=$((fails + $(grep -c '^FAIL ' "$HOME/login"))); for _ in {1..60}; do kill -0 "$(cat "$STATE/pid")" 2> /dev/null || return; sleep 0.05; done; echo "FAIL  the wallpaper is still there"; fails=$((fails + 1)); }
unproven() { check "$1" "$(jq "if .unproven==$2 then 1 else 0 end" "$state")" "$(jq -c .unproven "$state")"; }
login "the first one, a wallpaper is chosen" 0; unproven "logged out at once: nobody knows" '{"light":1}'
login "the second one" 3; unproven "after two good seconds: forgotten" '{}'
login "the third one" 0; unproven "at once again" '{"light":1}'; login "the fourth one" 3; unproven "and forgotten again" '{}'; login "the fifth one" 3; unproven "still" '{}' ;;
login)
export XDG_STATE_HOME=$STATE XDG_DATA_HOME=$FILES; state=$STATE/launcher/wallpaper.json
[[ $XDG_RUNTIME_DIR == */nested.*/run ]] || { echo "FAIL  this isn't the test compositor"; exit 1; }
setsid "$wall" run --seconds 15 --power-supply "$supply" 2>> "$STATE/log" & echo $! > "$STATE/pid"; for _ in {1..100}; do "$wall" status > /dev/null 2>&1 && break; sleep 0.05; done
[[ -s $state ]] || { "$wall" power --idle 0 --max-fps 30; "$wall" set light; }; until_is "$2" '.screens[0]|(.shader=="light" and .instead==false)' '[.screens[0].instead,.error]|tojson'; sleep "$ON_FOR"
umbriel msg session-quit skip-confirmation; sleep 2 ;;

dark)
echo "== chosen while there is no monitor"
start; "$wall" power --idle 0 --max-fps 30; umbriel msg output-disable $out; sleep 0.4; "$wall" set light; sleep 2.5; c=$(cpu); sleep 2; c=$(echo "$(cpu) $c" | awk '{print $1 - $2}')
check "the process sleeps" "$c < 20" "CPU $c ms in 2 s"; check "nothing is proven yet" "$(jq .unproven.light "$state") == 1" "$(jq -c .unproven "$state")"
umbriel msg output-enable $out; until_is "then there is one" '.screens[0].shader=="light"' '.screens[0].shader'; sleep 0.7
check "its first picture proves nothing either" "$(jq .unproven.light "$state") == 1" "$(jq -c .unproven "$state")"; sleep 2.3; check "but two good seconds do" "$(jq '.unproven|length' "$state") == 0" "$(jq -c .unproven "$state")"; stop ;;

heavy)
echo "== a shader that is too much"
start; "$wall" power --idle 0 --max-fps 60
# 0.6 million steps for each million pixels of 1 ms on this machine, so about 40 ms a frame at full size.
printf '// @fps 60\nvoid mainImage(out vec4 c, in vec2 p) { float x = p.x + time; for (int i = 0; i < 700; i++) x = sin(x + p.y) * 1.7 + fract(x); c = vec4(x, x * 0.5, 0.3, 1); }\n' > "$HOME/heavy.frag"
"$wall" set "$HOME/heavy.frag"; sleep 8; yes "slows down" '.screens[0]|(.fps<60 or .size<1)' '.screens[0]|"\(.fps) a second, size \(.size), \(.gpu_ms) ms each"'
sample 1; check "leaves room for others" "$gpu < 750" "GPU $gpu ms/s"; sed 's/^/      /' "$HOME/log"
printf 'void mainImage(out vec4 c, in vec2 p) { float x = p.x; while (true) x = sin(x); c = vec4(x); }\n' > "$HOME/endless.frag"
e=$("$wall" set "$HOME/endless.frag" 2>&1); r=$?; echo "      endless loop: code $r $e"; yes "an endless loop does no harm" '.screens|length==1' '.screens[0]|"\(.shader|split("/")|last)"'
stop ;;

once)
echo "== one that plays once"
printf '// @param green 0.0..1.0 = 0.0 Green\n// @once 2\n// @fps 30\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(progress, green, 0, 1); }\n' > "$shaders/dawn.frag"
at() { magick "$HOME/$1.png" -format '%[pixel:p{9,9}]' info:; }
start; "$wall" power --idle 0 --max-fps 60; "$wall" set dawn; sleep 0.8; yes "it plays" '.screens[0]|.time>0 and .time<2' '.screens[0].time'
until_is "to its end" '.screens[0].time==2' '.screens[0].time'; sleep 0.3; picture o1; check "whose picture stays" "$(magick "$HOME/o1.png" -format '%[fx:p{9,9}.r==1]' info:)" "$(at o1)"; still "and costs nothing"
"$wall" set dawn --param green=1; sleep 0.5; picture o2; check "a setting changes only the end" "$(get 'if .screens[0].time==2 then 1 else 0 end') && $(magick "$HOME/o2.png" -format '%[fx:p{9,9}.r==1&&p{9,9}.g==1]' info:)" "$(at o2)"
"$wall" set dawn --param green=1; sleep 0.6; yes "chosen once more it plays again" '.screens[0]|.time>0 and .time<2' '.screens[0].time'
"$wall" pause --why panel; sleep 0.2; a=$(get '.screens[0].time'); sleep 0.5; b=$(get '.screens[0].time'); "$wall" resume --why panel; check "waits for the window" "$a == $b && $a < 2" "$a and $b"; until_is "and goes on" '.screens[0].time==2' '.screens[0].time'
"$wall" pause; "$wall" set koi; sleep 1; "$wall" set dawn; until_is "with Animate off there is only the end" '.screens[0]|.shader=="dawn" and .time==2' '.screens[0]|[.shader,.time]'; sleep 1; picture o3; check "as a picture" "$(magick "$HOME/o3.png" -format '%[fx:p{9,9}.r==1]' info:)" "$(at o3)"; still "that stands still"
stop ;;

play)
echo "== one that plays over the wallpaper"
printf '// @once 1.5\n// @fps 30\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(0, 0, 1, 1) * step(p.x, resolution.x / 2.) * step(progress, .99); }\n' > "$shaders/wave.frag"
left() { magick "$HOME/$1.png" -format '%[pixel:p{99,99}]' info:; }; right() { magick "$HOME/$1.png" -format '%[pixel:p{1800,99}]' info:; }
start; "$wall" power --idle 0 --max-fps 60; e=$("$wall" play wave 2>&1); check "not without a wallpaper" "$(grep -c 'no wallpaper' <<< "$e")" "$e"
"$wall" set color:#400000; sleep 1; "$wall" play wave; sleep 0.6; yes "it plays" '.screens[0].plays=="wave" and .screens[0].shader=="color:#400000"' '.screens[0]|[.plays,.shader]'; picture v1
check "over the wallpaper, which shows through" "$(magick "$HOME/v1.png" -format '%[fx:p{99,99}.b==1&&p{99,99}.r==0&&p{1800,99}.b==0&&p{1800,99}.r>0.2]' info:)" "left $(left v1), right $(right v1)"
until_is "until it ends" '.screens[0].plays==null' '.screens[0].plays'; sleep 0.3; picture v2; check "then all is as before" "$(magick "$HOME/v2.png" -format '%k' info:) == 1" "$(left v2)"; still "and stands still"
check "it isn't remembered" "$(jq 'if .all.shader=="color:#400000" and .unproven=={} then 1 else 0 end' "$state")" "$(jq -c '[.all.shader,.unproven]' "$state")"
e=$("$wall" play koi 2>&1); check "one without an end" "$(grep -c 'goes on for ever' <<< "$e")" "$e"; printf '// @once 2\nvoid mainImage(out vec4 c, in vec2 p) { c = nothing; }\n' > "$shaders/bad.frag"
e=$("$wall" play bad 2>&1); check "one with a mistake" "$(grep -c 'bad' <<< "$e")" "$(tr '\n' ' ' <<< "$e" | cut -c1-100)"; yes "harms nothing" '.screens[0]|.shader=="color:#400000" and (.instead|not)' '.screens[0].shader'
"$wall" set earth; sleep 2; "$wall" play wave; "$wall" play wave; sleep 0.5; picture v3; check "over a heavy one, twice at once" "$(magick "$HOME/v3.png" -format '%[fx:p{99,99}.b==1]' info:)" "left $(left v3), right $(right v3)"; until_is "that ends too" '.screens[0].plays==null' '.screens[0].plays'
"$wall" pause; e=$("$wall" play wave 2>&1); check "not with Animate off" "$(grep -c 'stands still' <<< "$e")" "$e"; "$wall" resume
sed 's/@once 1.5/@once 40/' "$shaders/wave.frag" > "$shaders/tide.frag"; "$wall" set color:#400000; sleep 1; "$wall" play tide; sleep 0.6; yes "a long one plays" '.screens[0].plays=="tide"' '.screens[0].plays'
"$wall" pause; until_is "Animate off ends it" '.screens[0].plays==null' '.screens[0].plays'; sleep 0.3; picture v4; check "and it is gone" "$(magick "$HOME/v4.png" -format '%k' info:) == 1" "$(left v4)"; "$wall" resume; sleep 0.3; yes "for good" '.screens[0].plays==null' '.screens[0].plays'
"$wall" pause --why locked; "$wall" play tide; yes "one that waits" '.screens[0].plays=="tide"' '.screens[0].plays'; "$wall" pause; until_is "is gone as well" '.screens[0].plays==null' '.screens[0].plays'; "$wall" resume; "$wall" resume --why locked
"$wall" power --battery still --idle 0; "$wall" play tide; sleep 0.5; yes "on mains" '.screens[0].plays=="tide"' '.screens[0].plays'; echo 0 > "$supply/AC/online"; echo Discharging > "$supply/BAT/status"; sleep 5; until_is "still on battery ends it too" '.screens[0].plays==null' '[.screens[0].plays,.on_battery]'; stop ;;

follow)
echo "== settings that follow a value"
printf '// @param level 0.0..1.0 = 0.5 Level @follow box.full\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(level, 0, 0, 1); }\n' > "$shaders/level.frag"
{ cat "$shaders/level.frag" | sed 's/c = vec4(level, 0, 0, 1)/c = vec4(level, fract(time), 0, 1)/'; echo '// @fps 20'; } > "$shaders/wave.frag"
red() { picture "$1"; magick "$HOME/$1.png" -format '%[fx:p{9,9}.r]' info:; }; now='.screens[0].numbers.level'
start; "$wall" power --idle 0 --max-fps 60; "$wall" set level; sleep 1; yes "the number of the file, without a value" "$now==0.5" "$now"
"$wall" values box.full=1; sleep 0.35; m=$(red f1); sleep 1; check "a large step fades" "$m > 0.5 && $m < 1 && $(red f2) == 1" "red $m, then $(red f2)"; still "and stands still again"
get . > /dev/null; for _ in {1..10}; do "$wall" values box.full=1; done; sleep 0.3; yes "the same once more draws nothing" '.screens[0].frames==0' '.screens[0].frames'
"$wall" values box.full=0.98; sleep 0.4; yes "a small step is one picture" ".screens[0].frames==1 and ($now-0.98|fabs)<0.001" "[.screens[0].frames,$now]"
"$wall" set level --follow 'level=battery*0.01'; sleep 1.2; yes "the user lets it follow the battery" "($now-0.9|fabs)<0.001" "$now"
"$wall" set level --follow level=day; yes "or the time of day" "$now==1 or ($now>0 and $now<1)" "$now"; "$wall" set level --follow level=network; yes "or the network" ". as \$s|$now==\$s.values.network" "[$now,.values.network]"
"$wall" set level --follow level=; yes "or nothing" "$now==0.5" "$now"; "$wall" set level --param level=0.25; yes "a number ends it" "$now==0.25" "$now"
"$wall" set wave; sleep 1; "$wall" values box.full=0; sleep 0.9; a=$(get "$now"); moving "one that moves takes no picture more" 18 21; check "and glides" "$a > 0.05 && $a < 0.95" "$a on the way"; until_is "to the new number" "$now==0" "$now"
"$wall" values box.full=0.75 other.thing=3; stop; check "what it follows is kept" "$(jq 'if .values=={"box.full":0.75} then 1 else 0 end' "$state")" "$(jq -c .values "$state")"; check "for nobody else" "$(stat -c %a "$state") == 600" "$(stat -c %a "$state")"
start; until_is "and there again at the next start" "$now==0.75" "$now"; "$wall" values box.lid=1; until_is "a value that is taken back" "$now==0.5" "$now"; stop ;;

colours)
echo "== a theme with the colours of the wallpaper"
magick -size 800x500 gradient:'#0b1e3a-#3f7fc0' -fill '#ff9a3c' -draw 'circle 600,120 640,120' "$HOME/dark.png"; magick -size 800x500 gradient:'#f6e7d2-#f2a65e' "$HOME/bright.png"; magick -size 800x500 gradient:'#202020-#d0d0d0' "$HOME/grey.png"
launcher; sleep 0.5; say "theme wallpaper-light" > /dev/null; is "without a wallpaper: plain, and light" '^wallpaper-light light'; plain=$(theme); say "theme wallpaper" > /dev/null; is "or dark" '^wallpaper dark'
say "wallpaper $HOME/dark.png" > /dev/null; is "a dark picture" "$(of dark 0)"; say "wallpaper $HOME/bright.png" > /dev/null; is "a bright one" "$(of bright 0)"
say "theme wallpaper-light" > /dev/null; is "the light theme of the same" "^wallpaper-light light $(of bright 1)"; say "wallpaper $HOME/grey.png" > /dev/null; is "one without colour" "$(of grey 1)"
pid=$(get .pid); sleep 1.5; still "and nothing goes on after that"
exec 3>&-; wait $who; file=$XDG_CACHE_HOME/launcher/wallpaper-colours.json; before=$(stat -c %Y.%i "$file"); rm "$HOME/in"; launcher; is "known at the next start" "$(of grey 1)"; check "without another picture" "$([[ $(stat -c %Y.%i "$file") == "$before" ]] && echo 1)" "$(stat -c %y "$file")"
say "wallpaper koi" > /dev/null; is "a shader has some too" "$("$wall" colours '{"shader":"koi"}' | jq -r '.[1]|.accent' | xargs printf '%06x')"; say "wallpaper off" > /dev/null; is "off: plain again" "$plain"
exec 3>&-; wait $who ;;

change)
echo "== changes are soft"
start; "$wall" power --idle 0 --max-fps 60; "$wall" set color:#000000; sleep 1.2; "$wall" set color:#ffffff; sleep 0.35; picture mid; sleep 1; picture end
check "halfway from black to white" "$(magick "$HOME/mid.png" -format '%[fx:mean>0.05&&mean<0.95]' info:)" "mean $(magick "$HOME/mid.png" -format '%[fx:mean]' info:)"; check "then white" "$(magick "$HOME/end.png" -format '%[fx:mean==1]' info:)" "mean $(magick "$HOME/end.png" -format '%[fx:mean]' info:)"; still "and it stops"
"$wall" set contour; sleep 1.2; picture dark; "$wall" send '{"do":"theme","theme":{"name":"x","light":true,"bg":16511431,"surface":1,"fg":1,"dim":1,"accent":1,"good":1,"warn":1,"error":1,"info":1}}'; sleep 0.35; picture between; sleep 1; picture light
m() { magick "$HOME/$1.png" -format '%[fx:mean]' info:; }; check "another theme" "$(m dark) < $(m between) && $(m between) < $(m light)" "mean $(m dark), $(m between), $(m light)"
"$wall" values battery=10 weather.rain=0.4; "$wall" set earth; sleep 1.5; picture e1; "$wall" values battery=100; sleep 1.2; picture e2; check "a live value" "$(differs e1 e2) > 0" "differs by $(differs e1 e2)"
"$wall" set rain; sleep 0.2; "$wall" set koi; sleep 0.2; "$wall" set pond; sleep 1.2; yes "three quick changes" '.screens[0].shader=="pond"' '.screens[0].shader'; stop ;;
provider)
echo "== as part of the launcher"
launcher
sleep 1; check "nothing chosen: no process" "$("$wall" status 2>&1 | grep -c 'No wallpaper is running')" "$("$wall" status 2>&1)"
echo open >&3; echo "search wallpaper" >&3; for _ in {1..200}; do grep -q ' 13 with' "$HOME/said" && break; sleep 0.1; done; echo close >&3
check "small pictures of all shaders at once" "$(grep 'with a picture' "$HOME/said" | head -1 | grep -c ' 13 with') == 1" "$(grep 'with a picture' "$HOME/said" | head -1)"
say "wallpaper koi speed=0.5" > /dev/null; pid=$(get .pid); until_is "a command starts it" '.screens[0]|(.shader=="koi" and .params.speed==0.5)' '.screens[0]|[.shader,.params]'
say "shader set koi=1" > /dev/null; until_is "a setting, the others stay" '.screens[0].params=={"koi":1,"speed":0.5}' '.screens[0].params'
echo open >&3; until_is "stands still while the window is open" '.paused==["panel"]' '.paused'; still "really"; echo close >&3; until_is "and goes on" '.paused==[]' '.paused'
for _ in {1..30}; do echo open; echo close; done >&3; sleep 1.5; until_is "the last of many wins" '.paused==[]' '.paused'
picture p1; say "theme gruvbox-light" > /dev/null; sleep 2; picture p2; check "follows the theme" "$(differs p1 p2) > 0.05" "differs by $(differs p1 p2)"
echo "      $(say '?wallpaper koi' | cut -c1-150)"; echo "      $(say 'wallpaper dance')"; say "wallpaper $HOME/bad.jpg" | sed 's/^/      /'
t=$(say "shader list" | tail -n +2 | wc -l); check "a list with small pictures" "$t >= 14 && $(ls "$XDG_CACHE_HOME/launcher/shaders" | wc -l) >= 13" "$t shaders, $(ls "$XDG_CACHE_HOME/launcher/shaders" | wc -l) pictures"
check "found with its picture" "$(say '?koi' | grep -c 'File(')" "$(say '?koi' | head -1 | cut -c1-60)"
check "mistakes in plain words" "$(say "wallpaper nope" | grep -c 'failed: There is no wallpaper called “nope”') == 1 && $(say "wallpaper /nowhere/a.png" | grep -c "failed: Can't show /nowhere/a.png: this file doesn't exist") == 1" "$(say "wallpaper /nowhere/a.png" | tail -1 | cut -c1-120)"
say "shader export contour -o $HOME/image.png" > /dev/null; check "an image of the monitor's size" "$(magick identify "$HOME/image.png" 2>&1 | grep -c 1920x1080)" "$(magick identify -format '%wx%h' "$HOME/image.png" 2>&1)"
magick -size 300x200 xc:orange "$HOME/p.png"; say "wallpaper rain photo=$HOME/p.png" > /dev/null; sleep 1; picture rp; check "a shader over a photo" "$(magick "$HOME/rp.png" -resize 1x1! -format '%[fx:r>0.4&&r>2*b]' info:)" "mean $(magick "$HOME/rp.png" -resize 1x1! -format '%[pixel:p{0,0}]' info:)"; say "wallpaper koi" > /dev/null
echo open >&3; until_is "open again" '.paused==["panel"]' '.paused'; kill -9 $who; wait $who 2>/dev/null; exec 3>&-
yes "the launcher crashed, the wallpaper stays" ".pid==$pid" .pid
"$bin/examples/provider" < "$HOME/in" > "$HOME/said" 2>&1 & who=$!; exec 3> "$HOME/in"; until_is "the next one finds it and lets it go on" ".pid==$pid and .paused==[]" '[.pid,.paused]'
exec 3>&-; wait $who; cp "$wall" "$HOME/launcher-wallpaper"; "$wall" quit; sleep 0.3; "$HOME/launcher-wallpaper" run --seconds 40 2>> "$HOME/log" & sleep 1; yes "another version runs" ".program==\"$HOME/launcher-wallpaper\"" .program
"$bin/examples/provider" < "$HOME/in" > "$HOME/said" 2>&1 & who=$!; exec 3> "$HOME/in"; until_is "and is replaced" ".program==\"$wall\" and .screens[0].shader==\"koi\"" '[.program,.screens[0].shader]'
say "wallpaper off" > /dev/null; sleep 0.5; check "off ends it" "$("$wall" status 2>&1 | grep -c 'No wallpaper is running')" "$("$wall" status 2>&1)"; exec 3>&-; wait $who ;;
values)
echo "== numbers of plugins"
printf '// @param wet 0.0..1.0 = 0.2 Wet @follow weather.rain\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(vec3(wet), 1); }\n' > "$shaders/wet.frag"
printf '// @name There\n// @param wet 0.0..1.0 = 0.2 Wet @follow weather.rain\nuniform float wet;\nhalf4 main(float2 p) { return half4(wet, wet, wet, 1); }\n' > "$shaders/there.agsl"; launcher; sleep 1
grey() { local m; sleep 1.2; picture g; m=$(magick "$HOME/g.png" -format '%[fx:mean]' info:); check "$1" "$m > $2 - 0.02 && $m < $2 + 0.02" "mean $m"; }
echo "give weather.rain 0.9" >&3; say "wallpaper wet" > /dev/null; until_is "a wallpaper that starts later" '.screens[0].shader=="wet"' '.screens[0].shader'; grey "gets it" 0.9
echo "give weather.rain 0.4" >&3; grey "it changes" 0.4; echo "give weather.snow 1" >&3; grey "another one doesn't" 0.4
echo "give weather.rain" >&3; grey "taken back: its own setting again" 0.2; pid=$(get .pid); still "and it stops"
say "wallpaper there" > /dev/null; grey "one made for Kolahal" 0.2; echo "give weather.rain 0.7" >&3; grey "follows it too" 0.7
# Far more numbers than pictures it may draw. flood SECONDS LAST
flood() { (end=$((SECONDS + $1)) i=0; while ((SECONDS < end)); do "$wall" values weather.rain=0.$((100 + i++ % 800)); done; "$wall" values weather.rain="$2"; echo "$i" > "$HOME/sent") & flood=$!; }
sent() { wait $flood; check "so many came meanwhile" "$(< "$HOME/sent") > $1" "$(< "$HOME/sent") numbers"; }
printf '// @fps 60\n// @param wet 0.0..1.0 = 0.2 Wet @follow weather.rain\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(vec3(wet), 1); if (p.x < 1.0) c.b = fract(time); }\n' > "$shaders/moves.frag"
"$wall" power --idle 0 --max-fps 10; "$wall" set wet; sleep 2; flood 5 0.9; sleep 1.5; sample 2; check "a flood of them: no more pictures than the limit" "$n >= 5 && $n <= 21" "$n frames in 2 s at 10, GPU $gpu ms/s"; sent 100; grey "the last one counts" 0.9
"$wall" pause --why test; sleep 1; flood 3 0.3; sleep 0.5; sample 1.5; check "none while it is paused" "$n == 0 && $gpu < 1" "$n frames in 1.5 s, GPU $gpu ms/s"; sent 60; "$wall" resume --why test; grey "and what counts when it goes on is the last" 0.3
"$wall" power --idle 0 --max-fps 30; "$wall" set moves; sleep 2; sample 2; alone=$n; flood 4 0.6; sleep 1; sample 2; check "one that moves draws none for them" "$n >= 50 && $n <= 62" "$n frames in 2 s at 30, $alone without numbers, GPU $gpu ms/s"; sent 80; grey "and shows them" 0.6
sleep 1; "$wall" values weather.rain=0.1; sleep 0.6; picture g; m=$(magick "$HOME/g.png" -format '%[fx:mean]' info:); check "one alone is still a soft change" "$m > 0.13 && $m < 0.58" "mean $m on the way from 0.6 to 0.1"; sleep 1; grey "to the end" 0.1
"$wall" quit; exec 3>&-; wait $who ;;
kept)
echo "== numbers of plugins, and another start of the launcher"
printf '// @param wet 0.0..1.0 = 0.2 Wet @follow weather.rain\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(vec3(wet), 1); }\n' > "$shaders/wet.frag"
grey() { local m; sleep 1.2; picture g; m=$(magick "$HOME/g.png" -format '%[fx:mean]' info:); check "$1" "$m > $2 - 0.02 && $m < $2 + 0.02" "mean $m"; }
launcher; sleep 0.5; echo "give weather.rain 0.9" >&3; say "wallpaper wet" > /dev/null; grey "a plugin gives one" 0.9; pid=$(get .pid); exec 3>&-; wait $who; rm "$HOME/in"; launcher; start=$SECONDS
sleep 2; grey "it stays while the plugin has had no turn yet" 0.9; sleep $((12 - SECONDS + start)); grey "but not for ever" 0.2; yes "in the same wallpaper" ".pid==$pid" .pid; still "which stands still"
echo "give weather.rain 0.6" >&3; grey "and a new one counts again" 0.6; "$wall" quit; exec 3>&-; wait $who ;;
again)
echo "== the wallpaper crashes under the launcher"
mkdir -p "$(dirname "$state")"; echo '{"all":{"shader":"koi"}, "mon' > "$state"; launcher; sleep 1; l=$(say log); check "a damaged file: the log says why there is none" "$(grep -c "can't be read.*wallpaper-damaged-.*choose one" <<< "$l")" "$l"
check "and it is still there" "$(cat "$(dirname "$state")"/wallpaper-damaged-*.json 2>&1 | grep -c '"mon$')" "$(ls "$(dirname "$state")" | tr '\n' ' ')"
say "wallpaper koi" > /dev/null; sleep 2.5; first=$(get .pid); kill -USR1 $first
until_is "it is started again" ".pid!=$first and .screens[0].shader==\"koi\"" '[.pid,.screens[0].shader]|tojson'; sleep 2.5; l=$(say log); check "and the log says so" "$(grep -c 'crashed and was started again.*SIGUSR1' <<< "$l")" "$l"
kill -9 "$(get .pid)"; sleep 1.5; check "but only once" "$("$wall" status 2>&1 | grep -c 'No wallpaper is running')" "$("$wall" status 2>&1)"; l=$(say log); check "and the log says that too" "$(grep -c 'crashed again.*SIGKILL' <<< "$l")" "$l"
say "wallpaper koi" > /dev/null; until_is "the user can" '.screens[0].shader=="koi"' '.screens[0].shader'; "$wall" quit; sleep 1.5
check "quit is final" "$("$wall" status 2>&1 | grep -c 'No wallpaper is running')" "$("$wall" status 2>&1)"; l=$(say log); check "and no crash" "$(grep -c crashed <<< "$l") == 0" "$l"; exec 3>&-; wait $who ;;

page)
echo "== the page"
launcher; echo open >&3; echo wallpaper >&3; on_page "the gallery" 'gallery: .* of 15, at Some(0), \["photo Your own"\]'; on_page "a preview" 'preview: '; on_page "pictures come in" 'gallery: 14 pictures of 15'
echo "select 5" >&3; on_page "another shader, only looked at" 'about: Jellyfish'; check "so there is no wallpaper yet" "$("$wall" status 2>&1 | grep -c 'No wallpaper is running')" "$("$wall" status 2>&1)"
echo "enter koi" >&3; until_is "Enter uses it" '.screens[0].shader=="koi"' '.screens[0].shader'; on_page "and it is marked" 'gallery: .*koi In use'; on_page "nothing else to say" 'about: Koi | .*MIT$'
picture q1; for n in $(seq 2.95 -0.05 0); do echo "change 0/koi/koi $n"; done >&3; until_is "a slider changes it at once, while the window is open" '(.paused==["panel"]) and .screens[0].params.koi==0' '[.paused,.screens[0].params]'
sleep 0.4; picture q2; check "for all to see" "$(differs q1 q2) > 0.0005" "differs by $(differs q1 q2)"; on_page "in the preview too" 'preview: koi {"koi": 0.0}'
echo "button reset" >&3; until_is "back to its own settings" '.screens[0].params=={}' '.screens[0].params'; on_page "on the page as well" 'settings: .*"1/koi/koi", Slider { value: 3.0'
echo close >&3; echo "change animate false" >&3; until_is "Animate off" '.paused==["user"]' .paused; pid=$(get .pid); still "stands still"
"$wall" quit; sleep 0.3; echo "wallpaper koi" >&3; until_is "also after the next start" '.paused==["user"]' .paused; echo "change animate true" >&3; until_is "and on again" '.paused==[]' .paused
echo "enter photo" >&3; on_page "a photo has to be chosen" 'about: Photo .*Choose a photo first'; magick -size 300x200 xc:orange "$HOME/a b.png"; echo "change 1/photo/photo \"$HOME/a b.png\"" >&3; echo "button use" >&3
until_is "then it shows" '.screens[0].shader|startswith("photo:")' '.screens[0].shader|split("/")|last'; on_page "and is marked" 'gallery: .*photo In use'; mkdir -p "$HOME/Pictures"; echo "button image" >&3
for _ in {1..100}; do [[ -s "$HOME/Pictures/a b-1920x1080.png" ]] && break; sleep 0.1; done; check "an image, with the page closed" "$(grep -c 'page closed' "$HOME/said") == 1 && $(magick identify "$HOME/Pictures/a b-1920x1080.png" 2>&1 | grep -c 1920x1080)" "$(ls "$HOME/Pictures")"
umbriel output-create VIRT-1 1280x720@60 > /dev/null; sleep 1; echo wallpaper >&3; on_page "two monitors: a choice" 'settings: .*"monitor", Choice { value: "All monitors", options: \["All monitors", "HEADLESS-1", "VIRT-1"\]'
echo 'change monitor "VIRT-1"' >&3; echo "enter pond" >&3; until_is "one of them gets another" '[.screens[].shader|split(":")[0]]==["photo","pond"]' '[.screens[].shader|split("/")|last]'; on_page "as the page says" 'gallery: .*On HEADLESS-1.*On VIRT-1'
echo 'change monitor "All monitors"' >&3; echo "button off" >&3; for _ in {1..50}; do "$wall" status > /dev/null 2>&1 || break; sleep 0.1; done; check "Turn off" "$("$wall" status 2>&1 | grep -c 'No wallpaper is running')" "$("$wall" status 2>&1)"
echo "button desktop" >&3; sleep 0.3; check "See the desktop" "$(grep -c 'window hidden' "$HOME/said")" "$(tail -1 "$HOME/said" | cut -c1-60)"; exec 3>&-; wait $who ;;

search)
echo "== while the colours of the wallpaper are looked for"
magick -size 800x500 gradient:'#0b1e3a-#3f7fc0' "$HOME/dark.png"; magick -size 800x500 gradient:'#f6e7d2-#f2a65e' "$HOME/bright.png"; mkdir -p "$HOME/slow/examples"; cp "$bin/examples/provider" "$HOME/slow/examples/"
printf '#!/usr/bin/env bash\nif [[ $1 == colours && -e "%s/hang" ]]; then echo $$ >> "%s/asked"; exec sleep 30; fi\nexec "%s" "$@"\n' "$HOME" "$HOME" "$wall" > "$HOME/slow/examples/launcher-wallpaper"; chmod +x "$HOME/slow/examples/launcher-wallpaper"; : > "$HOME/asked"
asked() { for _ in {1..60}; do (($(wc -l < "$HOME/asked") >= $1)) && break; sleep 0.05; done; wc -l < "$HOME/asked"; }; alive() { local n=0 p; for p in $(cat "$HOME/asked"); do kill -0 "$p" 2> /dev/null && n=$((n + 1)); done; echo $n; }
quick() { local t=$(date +%s%N) v; for _ in {1..400}; do v=$(get "$2"); [[ $v == true ]] && break; sleep 0.05; done; t=$((($(date +%s%N) - t) / 1000000)); check "$1" "$t < 2000" "$t ms"; }
bin=$HOME/slow launcher; sleep 0.5; say "wallpaper $HOME/dark.png" > /dev/null; say "theme wallpaper" > /dev/null; is "found as always" "$(of dark 0)"
touch "$HOME/hang"; say "wallpaper koi" > /dev/null; check "now it takes for ever" "$(asked 1) == 1" "$(alive) at work"; echo open >&3; quick "the wallpaper still hears of the window" '.paused==["panel"]'; echo close >&3; quick "that closes too" '.paused==[]'
echo "give box.full 0.5" >&3; quick "and of numbers" '.values["box.full"]==0.5'; t=$(theme); check "the theme stays until there are others" "$(grep -c "$(of dark 0)" <<< "$t")" "$t"
say "wallpaper rain" > /dev/null; n=$(asked 2); sleep 0.3; check "for another wallpaper the first search ends" "$n == 2 && $(alive) == 1" "$n asked, $(alive) at work"; say "theme gruvbox-light" > /dev/null; for _ in {1..40}; do n=$(jq -r .theme.name "$state"); [[ $n == gruvbox-light ]] && break; sleep 0.05; done; check "another theme doesn't wait for it" "$([[ $n == gruvbox-light ]] && echo 1)" "$n"
say "theme wallpaper" > /dev/null; rm "$HOME/hang"; say "wallpaper $HOME/bright.png" > /dev/null; is "the last wallpaper counts" "$(of bright 0)"; check "and nobody searches any more" "$(alive) == 0" "$(alive)"
half() { printf 'void mainImage(out vec4 c, in vec2 p) { c = p.x > resolution.x / 2. ? vec4(%s, 1) : vec4(%s, 1); }\n' "$1" "$2" > "$shaders/flag.frag"; }; half 1,0,0 0,1,0; say "theme wallpaper-light" > /dev/null; say "wallpaper flag" > /dev/null; is "a file of the user's" "$(made flag 1)"; a=$(made flag 1)
half 0,0,1 0,0,.6; b=$(made flag 1); is "is changed, and so is the theme" "$b"; check "which isn't what it was" "$([[ $a != "$b" ]] && echo 1)" "$a, $b"; for _ in {1..60}; do n=$(jq -r .theme.accent "$state" | xargs printf '%06x'); [[ $b == *"$n" ]] && break; sleep 0.05; done; check "in the wallpaper too" "$([[ $b == *"$n" ]] && echo 1)" "$n"
half nothing 0,0,1; sleep 1.5; is "a mistake in it changes nothing" "$b"; rm "$shaders/flag.frag"; sleep 0.4; half 1,.5,0 1,.4,0; is "gone and there again" "$(made flag 1)"; pid=$(get .pid); sleep 1; still "and nothing goes on after that"
"$wall" quit; exec 3>&-; wait $who ;;
desktop)
echo "== a theme that follows the desktop, and another start of the launcher"
printf 'void mainImage(out vec4 c, in vec2 p) { c = bg; }\n' > "$shaders/paper.frag"; mean() { picture d; magick "$HOME/d.png" -format '%[fx:mean]' info:; }; becomes() { local m; for _ in {1..60}; do m=$(mean); awk "BEGIN{exit !($m $2)}" && break; sleep 0.1; done; check "$1" "$m $2" "mean $m"; }
launcher; sleep 0.5; say "wallpaper paper" > /dev/null; echo "desktop light" >&3; say "theme nord-auto" > /dev/null; becomes "a light desktop" "> 0.8"; sleep 1; pid=$(get .pid); exec 3>&-; wait $who; rm "$HOME/in"
launcher; low=1; for _ in {1..12}; do m=$(mean); low=$(awk "BEGIN{print ($m < $low) ? $m : $low}"); sleep 0.1; done; check "it stays light until the desktop has said something" "$low > 0.8" "never below $low"; yes "with the same wallpaper" ".pid==$pid" .pid
echo "desktop light" >&3; low=1; for _ in {1..8}; do m=$(mean); low=$(awk "BEGIN{print ($m < $low) ? $m : $low}"); sleep 0.1; done; check "and after that" "$low > 0.8" "never below $low"; echo "desktop dark" >&3; becomes "dark when it wants that" "< 0.3"
wrong=0; for _ in {1..12}; do for _ in {1..10}; do echo "desktop light"; echo "desktop dark"; done >&3; for _ in {1..30}; do sleep 0.1; m=$(mean); awk "BEGIN{exit !($m < 0.3)}" && break; done; sleep 0.3; m=$(mean); awk "BEGIN{exit !($m < 0.3)}" || wrong=$((wrong + 1)); echo "desktop light" >&3; sleep 0.4; done; check "after many changes in a moment the last one counts" "$wrong == 0" "wrong $wrong of 12 times"; exec 3>&-; wait $who; rm "$HOME/in"
launcher; sleep 0.5; say "theme gruvbox-light" > /dev/null; becomes "one that follows nothing waits for nobody" "> 0.8"; "$wall" quit; exec 3>&-; wait $who ;;
full)
echo "== a wallpaper that can't be saved"
launcher; sleep 0.5; chmod 500 "$(dirname "$state")"; t=$(say "wallpaper koi"); check "the first one: says so" "$(grep -c "only until the next start. Can't save" <<< "$t")" "$(tr '\n' ' ' <<< "$t")"; sleep 1; yes "and is on" '.screens[0].shader=="koi"' '.screens[0].shader'
t=$(say "wallpaper koi speed=0.5"); check "a setting" "$(grep -c "only until the next start. Can't save" <<< "$t")" "$(tr '\n' ' ' <<< "$t")"; chmod 700 "$(dirname "$state")"
t=$(say "wallpaper koi speed=1.5"); check "nothing to say when there is room again" "$(grep -c "Can't save" <<< "$t") == 0" "$(jq -c .all "$state")"; say "wallpaper off" > /dev/null; sleep 0.5; check "off ends it" "$("$wall" status 2>&1 | grep -c 'No wallpaper is running')" "$("$wall" status 2>&1)"; exec 3>&-; wait $who ;;
pointer)
echo "== the pointer over the wallpaper"
start; "$wall" power --idle 0 --max-fps 60; "$wall" set koi; sleep 1; yes "nothing for a shader without a use for it" '.screens[0].pointer|not' '.screens[0].pointer'
# Only the pointer, no time: white around it.
printf 'void mainImage(out vec4 c, in vec2 p) { c = vec4(vec3(distance(p, pointer) < 60. ? 1. : 0.), 1); }\n' > "$shaders/spot.frag"
"$wall" set spot; sleep 1.2; yes "but for this one" '.screens[0].pointer' '.screens[0].pointer'; still "a still one waits"
move() { wlrctl pointer move -9999 -9999; wlrctl pointer move "$1" "$2"; sleep 0.3; }
at() { magick "$HOME/$1.png" -format "%[fx:p{$2,$3}.r]" info:; }
move 400 200; picture s1; check "follows, in pixels" "$(at s1 500 250) == 1 && $(at s1 500 1080-250) == 0" "at 400,200 of 1536x864: $(at s1 500 250), mirrored $(at s1 500 1080-250)"; still "and rests again"
get . > /dev/null; for _ in {1..20}; do wlrctl pointer move 5 0; done; sleep 0.3; sample=$(get '.screens[0]|[.frames,.seconds]|@csv'); check "never more pictures than its rate" "$(awk -F, '{print ($1 <= $2 * 30 + 2 && $1 > 0)}' <<< "$sample")" "frames and seconds: $sample"
"$wall" pause; get . > /dev/null; wlrctl pointer move 50 50; sleep 0.3; yes "not while it stands still" '.screens[0].frames==0' '.screens[0].frames'; "$wall" resume; sleep 0.3
printf 'void mainImage(out vec4 c, in vec2 p) { c = vec4(vec3(max(0., 1. - pointerAge / 2.)), 1); }\n' > "$shaders/fade.frag"
"$wall" set fade; sleep 1; move 300 300; picture f1; sleep 2.5; picture f2; check "one that asks for its age fades" "$(at f1 9 9) > 0.3 && $(at f2 9 9) == 0" "$(at f1 9 9), later $(at f2 9 9)"; sleep 4; still "and stops after a while"
printf 'void mainImage(out vec4 c, in vec2 p) { c = vec4(iMouse.z > 0. ? 1. : 0., length(iMouse.xy) > 0. ? 1. : 0., 0, 1); }\n' > "$shaders/toy.frag"
"$wall" set toy; sleep 1.2; picture t1; wlrctl pointer move 5 5; wlrctl pointer click left; sleep 0.3; picture t2; c() { magick "$HOME/$1.png" -format '%[pixel:p{9,9}]' info:; }; check "iMouse knows only clicks" "$(magick "$HOME/t1.png" -format '%[fx:p{9,9}.g==0]' info:) && $(magick "$HOME/t2.png" -format '%[fx:p{9,9}.g==1&&p{9,9}.r==0]' info:)" "$(c t1), after a click $(c t2)"
"$wall" set contour; sleep 1; move 700 400; picture h1; sleep 0.1; move 1200 600; picture h2; check "contour raises a hill there" "$(differs h1 h2) > 0.001" "differs by $(differs h1 h2)"
window --state fullscreen; sleep 0.3; get . > /dev/null; wlrctl pointer move -9 -9; sleep 0.5; yes "nothing under a window" '.screens[0].frames==0' '.screens[0].frames'; close_window; stop ;;
*) echo "FAIL  no such section: $1"; exit 1 ;;
esac
exit $((fails > 0))
