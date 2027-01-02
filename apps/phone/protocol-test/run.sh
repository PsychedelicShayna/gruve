#!/bin/sh
# Shared Go/Kotlin wire vectors, transport boundaries, spectrogram math, what a press sends and what the screen shows.
set -eu
cd "$(dirname "$0")"
src=../app/src/main/java/dev/shayna/voiceportal
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
keytool -genkeypair -alias portal -keyalg EC -groupname secp256r1 \
	-storetype PKCS12 -keystore "$out/server.p12" -storepass test-only-password \
	-keypass test-only-password -dname CN=voiceportal-test -validity 2 -noprompt
kotlinc -nowarn -d "$out/test.jar" -include-runtime \
	"$src/ClipboardFrame.kt" "$src/ClipboardSender.kt" \
	"$src/PortalProtocol.kt" "$src/KeyCatalog.kt" "$src/Spectrogram.kt" "$src/PinnedTls.kt" "$src/SecureAudio.kt" \
	"$src/AudioRenewal.kt" AudioRenewalTest.kt "$src/InputConnection.kt" \
	"$src/Slot.kt" "$src/PhoneAction.kt" "$src/ModifierLatch.kt" "$src/KeyRepeat.kt" \
	"$src/MotionBuffer.kt" "$src/InputPlan.kt" RemoteLogicTest.kt \
	"$src/UiChoices.kt" "$src/ui/ScreenState.kt" "$src/ui/Arrangement.kt" "$src/ui/LabelFit.kt" ScreenLogicTest.kt \
	"$src/ui/PadGestures.kt" "$src/ui/PadEditor.kt" PadGesturesTest.kt \
	"$src/ui/DeckGeometry.kt" DeckGeometryTest.kt \
	"$src/ui/VoiceParts.kt" VoicePartsTest.kt \
	ClipboardFrameTest.kt PortalProtocolTest.kt SecureTransportTest.kt InputConnectionTest.kt
java -cp "$out/test.jar" ClipboardFrameTestKt ../../../link/testdata/clipboard-vectors.txt
java -cp "$out/test.jar" PortalProtocolTestKt ../../../link/testdata/portal-vectors.txt
java -cp "$out/test.jar" SecureTransportTestKt ../../../link/testdata/audio-vectors.txt "$out/server.p12"
java -cp "$out/test.jar" InputConnectionTestKt "$out/server.p12"
java -cp "$out/test.jar" AudioRenewalTestKt
java -cp "$out/test.jar" RemoteLogicTestKt
java -cp "$out/test.jar" ScreenLogicTestKt
java -cp "$out/test.jar" PadGesturesTestKt
java -cp "$out/test.jar" DeckGeometryTestKt
java -cp "$out/test.jar" VoicePartsTestKt
