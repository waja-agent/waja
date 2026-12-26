---
name: Find root cause
description: Find why something fails before changing it. Use for a bug, a failing test, a crash, wrong output, or a program that has become slow, above all when a first fix did not help.
version: 1
---
# Find root cause

Do not change code to see whether it helps. Find out first why it fails. A change without a cause hides the fault and adds another one.

## 1. See it fail

- Read the whole message, with the first error and not only the last one.
- Make it fail with one command, as small and as fast as you can. Write down the command, what you expected and what came.
- When it fails only sometimes, run it many times and note what is different: order, time, load, data.
- When you cannot make it fail, gather more facts. Do not guess at a fix.

## 2. Find where it begins

- Look at what changed: the last commits, versions of packages, settings, data.
- Follow the wrong value back to where it was right for the last time. The place that reports the error is seldom the place that makes it.
- In a system of several parts look at what goes into each part and what comes out. The fault is where good goes in and bad comes out.
- Compare with something alike that works, and list every difference, also those that seem not to matter.
- When a commit broke it and there are many, let `git bisect` find it.

## 3. Name the cause

Write one sentence: "It fails because ..., which I can see from ...". Then try to prove yourself wrong with the smallest test that would come out differently if you were.

When it was wrong, go back to step 2 with what you have learned. Take back what you changed for the test.

## 4. Fix it once

1. Write a test that fails for this cause, and see it fail.
2. Make the smallest change at the place where the fault begins.
3. See the new test pass, and then all others.
4. Look for the same mistake in other places.

When three fixes did not help, stop. Then the picture of how it works is wrong, or the design is. Say so, and tell the user what you know.

## How to answer

Say what failed, the cause with the line where it is, what you changed, and which command shows that it works now. Say also what you are not sure of.
