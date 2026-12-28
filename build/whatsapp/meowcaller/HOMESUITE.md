What HomeSuite changed in this copy (from BERNARDO31P/mautrix-whatsapp-call v0.2.0):
- relay_search.go: the caller of a direct call is told which relay this side joins (after purpshell/meowcaller#74), a
  call that hears nothing goes on through the next relay, a call answered elsewhere stops ringing.
- engine_media.go: a line in the log when pictures are left out because the camera counts as off.
