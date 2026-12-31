What HomeSuite changed in this copy (from BERNARDO31P/mautrix-whatsapp-call v0.2.0):
- relay_search.go: the caller of a direct call is told which relay this side joins (after purpshell/meowcaller#74), a
  call that hears nothing goes on through the next relay, a call answered elsewhere stops ringing.
- relay_sides.go: a direct call is at every relay of its offer (after purpshell/meowcaller#26).
- a camera that is turned off in a direct call is "stopped" (6), not "no video" (0): see setVideoEnabledOwned.
- a whole picture that is missing is asked for again with every report, not three times only.
- video of a direct call: "4" as a phone's orientation no longer hides that its camera is on; pictures that go on after
  the camera counted as off are shown; reports about them also while our camera is off; the extension is read without
  the short offset; and the log says how many came, were unlocked and were whole.
- sound that begins anew in the middle of a call (the phone's camera goes on) is played on: seenPackets also looks at the
  packet's time, audioTimestampAdmission knows a new beginning from lateness, and UnprotectAudio one in the counting.
- sound that comes wrapped (RED, payload type 121, or as 120) is unwrapped before it is decoded (after
  purpshell/meowcaller#77): the decoder took the wrapping for silence, and the other person was never heard.
