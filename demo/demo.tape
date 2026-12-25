# Run with demo/render.sh to encode both the website MP4 and the README GIF.
Output target/demo-frames/

Set Width 2560
Set Height 1440
Set FontSize 32
Set Padding 16
Set Theme { "name": "crossoff", "background": "#1d202f", "foreground": "#c0caf5", "cursor": "#7aa2f7" }
Set Framerate 30
Set TypingSpeed 10ms

Hide
Type "python3 demo/record.py"
Enter
Sleep 800ms
Show
Sleep 14s
Hide
Sleep 3s
