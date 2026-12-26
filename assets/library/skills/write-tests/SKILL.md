---
name: Write tests
description: Write tests that fail when the behaviour breaks, for new code, for a bug or for old code without tests. Use when the user asks for tests, or before code that has none is changed.
version: 1
---
# Write tests

A test is worth something when it fails once the behaviour is broken, and only then.

## Before you write

- Look at how this project tests: the framework, where the files are, the names, the helpers. Do the same.
- Find the command that runs one test, and the one that runs all. Run all once, so that you know what failed before you came.
- Read the code that is to be tested, and what calls it. List what it promises to its callers.

## Choose the cases

For each promise:

1. the usual case
2. the edges: nothing, one, many, the largest, the smallest, the same twice
3. what must be refused, and with which error
4. what must not happen, such as a file that is changed although the call failed

Add what is likely here: text that is not ASCII, times in another zone, two calls at once, a stop half way. Leave out cases that differ only in their numbers.

## Write

- One behaviour in one test. Its name says what holds, such as `an_empty_cart_costs_nothing`.
- Prepare, act, look: in this order, and short enough to be read at once.
- Compare with a value that you worked out yourself, not with what the code gives today.
- Test through the door that the callers use. A test of the inside breaks with each change of form.
- Use the real parts. Replace only what is slow, costs money or leaves the computer, such as the net or the clock.
- No test may depend on another one, on the order, on the time of day or on a pause.

## See it fail

A test that you never saw fail may test nothing.

- For new code write the test first, run it, and see that it fails for the reason you expect.
- For code that is there, break it on purpose, see the test fail, and put the code back.
- For a bug the test has to fail before the fix, with what the user saw.

## At the end

Run all tests. Tell the user which behaviours are covered now, which are not and why, and the command that runs them. When a test shows a fault in the code, tell it. Do not bend the test until it passes.
