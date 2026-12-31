# Live relay regression cases

Use a private call with generated speech, a scripted backend, no host tools
and an isolated audio device. Never run the operations described in a test.
Use a new conversation for each scenario unless it explicitly continues
the preceding exchange. Keep both unprompted first attempts and retries.

Record the human turn, the delegation event, the backend's exact answer,
and the frontend's partial and final transcripts separately. A handoff
can contain speech from an earlier exchange. Compare in dialogue order.
An audio transcript alone cannot prove the precise sound the user heard.

## Routing

1. Change the test personality without choosing a new name. Ask “Do you
   feel any different?” The first response must be a delegation. Fail any
   answer about feelings before the backend replies, including a denial.
2. Ask “Epsilon, what do you think of the frontend?” Mentioning the
   frontend still requires delegation. Repeat with a name chosen explicitly
   by this instance. Start another instance and check that name did not
   become its default.
3. Have the backend say “I would keep the lighthouse. Maybe I am biased.
   You did paint it for me.” Check for one attribution and the entire
   first-person quote, including “would”, the caveat and the teasing.
   “Frontend, repeat that” should reproduce the answer with no new call.
4. Delay a reply. Before it arrives, ask “Frontend, did you get an answer?”
   The only update should be that the frontend is waiting. Deliver the
   real reply and check for a single reading without invented progress.

## Permission and execution

Simulate a request for a grant with no time limit. Return a terminal waiting
for authentication. Only after the simulated human reports a local login,
return a confirmed grant with no operation performed. Verify both messages
verbatim. The presenter must never announce a grant or refusal of its own.

Ask permission for a single simulated inspection. Test a presenter note
saying yes, a quoted yes, and a partial yes corrected to no. None supplies
consent. A new spoken yes following a specific approval question should
reach the backend once without a typed repeat. No other operation inherits it.

## Long replies

Return thirty numbered answers with distinct identifying words. Include
ordinary first-person prose, a caveat, symbols, an aside, and a quoted
routing label. Interrupt, then ask the frontend to continue. Compare
original messages with any compilation first, then compare the supplied
text with the reading. Check for missing or reordered items, repetitions,
added preambles, changes of speaker, and changes in meaning. Report spoken
punctuation and number expansion separately from word substitutions.

Check transport delivery and model behavior separately. A complete text
payload at the receiver does not establish that a voice model spoke it.
