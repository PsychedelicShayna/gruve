package dev.shayna.voiceportal

/** The four faces of the deck, in the order of their tabs. */
enum class FaceId { KEYS, VOICE, MIC, MORE }

/** How far the deck is pulled up: only its grabber, its bottom row, or everything. */
enum class Detent { CLOSED, PEEK, OPEN }

/** How the left button is held: by resting on the pad, or by a tap and then a second touch. */
enum class TapMode { HOLD, TAPDRAG }

enum class StripSide { RIGHT, LEFT, OFF }
