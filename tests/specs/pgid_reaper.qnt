module pgid_reaper {
  var state: str
  var registered: bool
  var tracked_handle: bool
  var pending_release: bool
  var ticks: int
  var max_ticks: int

  action init = all {
    state' = "Running",
    registered' = true,
    tracked_handle' = true,
    pending_release' = false,
    ticks' = 0,
    max_ticks' = 3,
  }

  action send_sigint = all {
    state == "Running",
    registered == true,
    state' = "SigIntSent",
    registered' = registered,
    tracked_handle' = tracked_handle,
    pending_release' = pending_release,
    ticks' = ticks + 1,
    max_ticks' = max_ticks,
  }

  action drop_schedule_terminate = all {
    state == "Running" or state == "SigIntSent",
    registered == true,
    state' = "Scheduled",
    registered' = registered,
    tracked_handle' = tracked_handle,
    pending_release' = pending_release,
    ticks' = ticks + 1,
    max_ticks' = max_ticks,
  }

  action unregister_and_queue_release = all {
    registered == true,
    state != "Reaped",
    state' = "Reaped",
    registered' = false,
    tracked_handle' = false,
    pending_release' = true,
    ticks' = ticks,
    max_ticks' = max_ticks,
  }

  action reaper_complete_release = all {
    pending_release == true,
    state' = state,
    registered' = registered,
    tracked_handle' = tracked_handle,
    pending_release' = false,
    ticks' = ticks,
    max_ticks' = max_ticks,
  }

  action reaper_deadline_kill = all {
    state == "Scheduled",
    registered == true,
    state' = "Reaped",
    registered' = false,
    tracked_handle' = false,
    pending_release' = false,
    ticks' = ticks + 1,
    max_ticks' = max_ticks,
  }

  action drain_escalate_pending = all {
    registered == true,
    state != "Reaped",
    state' = "Reaped",
    registered' = false,
    tracked_handle' = false,
    pending_release' = false,
    ticks' = ticks,
    max_ticks' = max_ticks,
  }

  action stay_reaped = all {
    state == "Reaped",
    pending_release == false,
    state' = state,
    registered' = registered,
    tracked_handle' = tracked_handle,
    pending_release' = pending_release,
    ticks' = ticks,
    max_ticks' = max_ticks,
  }

  action step = any {
    send_sigint,
    drop_schedule_terminate,
    unregister_and_queue_release,
    reaper_complete_release,
    reaper_deadline_kill,
    drain_escalate_pending,
    stay_reaped,
  }

  val bounded_escalation = ticks <= max_ticks
  val terminates_at_deadline = (ticks == max_ticks) implies (state == "Reaped")
  val no_leaked_handle_when_reaped =
    (state == "Reaped") implies (not(registered) and not(tracked_handle))
  val handle_implies_registered = tracked_handle implies registered
  val inv =
    bounded_escalation
      and terminates_at_deadline
      and no_leaked_handle_when_reaped
      and handle_implies_registered
}
