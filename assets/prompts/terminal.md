persistent bash per session, starts in cwd
batch related steps. parallel calls need distinct sessions. sample large inputs, compute in shell, filter output
job of minutes: first run it on one or two items and check all it made. then run the rest in a session of its own with wait_seconds up to 540, which returns as soon as it ends or fails, and once after a minute with what it printed so far: read that, end with reset if wrong, else wait on
never sleep to wait for a job, never start one with nohup or &: a job that failed at once is then found minutes later
if still running, same session with wait_seconds and no command to wait, input to answer (\u0003 for Ctrl+C), reset to end
background notifies on completion, ends with agent. nohup only for a service that has to outlive the chat
