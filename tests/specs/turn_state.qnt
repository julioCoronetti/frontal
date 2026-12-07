module turn_state {
  type TurnPhase = str

  var phase: TurnPhase
  var active_gen: int
  var pending_gen: int
  var has_pending: bool
  var stale_applied: bool

  action init = all {
    phase' = "Idle",
    active_gen' = 0,
    pending_gen' = 0,
    has_pending' = false,
    stale_applied' = false,
  }

  action submit_turn = all {
    phase == "Idle",
    phase' = "Active",
    active_gen' = active_gen,
    pending_gen' = pending_gen,
    has_pending' = has_pending,
    stale_applied' = stale_applied,
  }

  action start_respawn = all {
    active_gen' = active_gen + 1,
    pending_gen' = active_gen + 1,
    has_pending' = true,
    phase' = "Idle",
    stale_applied' = stale_applied,
  }

  action finish_pending_current = all {
    has_pending,
    pending_gen == active_gen,
    has_pending' = false,
    phase' = "Idle",
    active_gen' = active_gen,
    pending_gen' = pending_gen,
    stale_applied' = stale_applied,
  }

  action arrive_stale_completion = all {
    active_gen > 0,
    nondet stale_g = 0.to(active_gen - 1).oneOf()
    all {
      stale_g != active_gen,
      stale_applied' = false,
      phase' = phase,
      active_gen' = active_gen,
      pending_gen' = pending_gen,
      has_pending' = has_pending,
    }
  }

  action complete_turn = all {
    phase == "Active",
    phase' = "Idle",
    active_gen' = active_gen,
    pending_gen' = pending_gen,
    has_pending' = has_pending,
    stale_applied' = stale_applied,
  }

  action step = any {
    submit_turn,
    start_respawn,
    finish_pending_current,
    arrive_stale_completion,
    complete_turn,
  }

  val no_stale_op_applied = not(stale_applied)
  val monotonic_generation = active_gen >= 0 and pending_gen <= active_gen
  val valid_phase = phase == "Idle" or phase == "Active"
  val inv = no_stale_op_applied and monotonic_generation and valid_phase
}
