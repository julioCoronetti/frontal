module pgid_reaper {
  var state: str
  var ticks: int
  var max_ticks: int

  action init = all {
    state' = "Running",
    ticks' = 0,
    max_ticks' = 3,
  }

  action send_sigint = all {
    state == "Running",
    state' = "SigIntSent",
    ticks' = ticks + 1,
    max_ticks' = max_ticks,
  }

  action escalate_sigterm = all {
    state == "SigIntSent",
    state' = "SigTermSent",
    ticks' = ticks + 1,
    max_ticks' = max_ticks,
  }

  action escalate_sigkill = all {
    state == "SigTermSent",
    state' = "Reaped",
    ticks' = ticks + 1,
    max_ticks' = max_ticks,
  }

  action exit_gracefully = all {
    state == "SigIntSent" or state == "SigTermSent",
    state' = "Reaped",
    ticks' = ticks,
    max_ticks' = max_ticks,
  }

  action stay_reaped = all {
    state == "Reaped",
    state' = "Reaped",
    ticks' = ticks,
    max_ticks' = max_ticks,
  }

  action step = any {
    send_sigint,
    escalate_sigterm,
    escalate_sigkill,
    exit_gracefully,
    stay_reaped,
  }

  val bounded_escalation = ticks <= max_ticks
  val terminates_at_deadline = (ticks == max_ticks) implies (state == "Reaped")
  val inv = bounded_escalation and terminates_at_deadline
}
