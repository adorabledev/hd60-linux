# Test fixtures

`tiny.ts` — 1 s, 160×90 testsrc at 25 fps, H.264 with 2 B-frames (like the HD60's IBBP GOP),
plus a 440 Hz MP2 tone; 25 video and 42 audio PES. Made with:

    ffmpeg -f lavfi -i testsrc=size=160x90:rate=25:duration=1 \
           -f lavfi -i sine=frequency=440:duration=1:sample_rate=48000 \
           -c:v libx264 -preset veryfast -bf 2 -g 12 -pix_fmt yuv420p -c:a mp2 -b:a 128k \
           -f mpegts tiny.ts
