# vhs tape for scripts/screenshots.sh: shows `hudr preview` in a real terminal
# and screenshots it. $HUDR and $HUDR_CONFIG come from the script.
Set Shell bash
Set FontFamily "Hack Nerd Font Mono"
Set FontSize 16
Set Width 1280
Set Height 300
Set Padding 24
Set Theme "TokyoNight"
Set WindowBar Colorful

Hide
Type `PS1=""; clear; "$HUDR" preview --width 120 --config "$HUDR_CONFIG" --color always --icons nerd`
Enter
Sleep 1s
Show
Screenshot docs/images/preview.png
