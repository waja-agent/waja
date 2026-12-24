# Swarm Dashboard in the theme of the team card

Date: 2026-12-25
Status: approved (approach A)
Mock-ups: https://claude.ai/artifact/HwWSM1cLJZyTQdjosd13DX (private to its owner)

## Why

The card of a team in the chat has an office, lanes of time, one bar of states and figures for its workers. The dashboard behind it still looks like another program: large filter boxes, a dotted graph, tinted nodes and other faces. It should read as the same thing, seen closer.

## Approaches

- **A. One frame with three views (chosen).** The dashboard takes the head, the bar, the switch, the office and the lanes of the card, and adds the delegation graph as a third view. The office has to move on this page too.
- **B. Only a new look for the graph.** Less work, but the dashboard would have no office.

## What it is

- One bordered card fills the page. Its head tells the title, the time and the counts, with the bar of states below. At the right is the switch: Agent Office, Agent Monitor, Workflow (สายงาน).
- The counts are the filters. A press picks one out, a second press shows everyone again. Only counts above zero are shown, and the one that is picked.
- The page opens in the view that the chat uses. A choice made here does not change the chat or the kept setting. "View workflow" in the chat opens the graph.
- **Agent Office:** the office above, the facts and the lanes below. The filter pales the figures that do not match.
- **Agent Monitor:** one lane for each worker with its task, its role and a scale of time.
- **Workflow:** the graph with its pan, zoom, focus and fit. A node shows the figure, the task and the state. Grey wires, blue for the way to the chosen worker.
- **Details at the right:** figure, role, state, task, result, where the time went, the delegation path, then what is there only sometimes: the review, the model and its tokens, the workers it hired, the working copy.
- While requests wait for the user the button at the top reads "Review N in chat", otherwise "Back to chat".
- Figures stand for the workers everywhere on this page. Colour tells the state only. What is chosen has the blue of a selection or the grey of a pressed row.

## Limits

- Nothing changes in the protocol, the settings that are kept or the card in the chat.
- Light, dark, Thai, English, reduced motion and a window of 360 points all have to work. In a narrow window the details take the place of the view, as before.
- No new dependency. The heads of the figures are cut from the sheets that are there.

## Left to the builder

- How the counts wrap in a narrow window, the steps of the scale of time, and how tall the office may get in a low window.
