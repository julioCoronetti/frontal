module turn_state {
  type TurnPhase = str

  var phase: TurnPhase
  var active_gen: int
  var pending_gen: int
  var has_pending: bool
  var applied_gen: int

  action init = all {
    phase' = "Idle",
    active_gen' = 0,
    pending_gen' = 0,
    has_pending' = false,
    applied_gen' = -1,
  }

  action submit_turn = all {
    phase == "Idle",
    phase' = "Active",
    active_gen' = active_gen,
    pending_gen' = pending_gen,
    has_pending' = has_pending,
    applied_gen' = applied_gen,
  }

  action start_respawn = all {
    active_gen' = active_gen + 1,
    pending_gen' = active_gen + 1,
    has_pending' = true,
    phase' = "Idle",
    applied_gen' = -1,
  }

  action finish_pending_current = all {
    has_pending,
    pending_gen == active_gen,
    has_pending' = false,
    phase' = "Idle",
    active_gen' = active_gen,
    pending_gen' = pending_gen,
    applied_gen' = applied_gen,
  }

  action arrive_completion = all {
    active_gen > 0,
    nondet incoming_g = 0.to(active_gen).oneOf()
    all {
      phase' = if (incoming_g == active_gen) "Idle" else phase,
      has_pending' = if (incoming_g == active_gen and pending_gen == incoming_g) false else has_pending,
      applied_gen' = if (incoming_g == active_gen) incoming_g else applied_gen,
      active_gen' = active_gen,
      pending_gen' = pending_gen,
    }
  }

  action complete_turn = all {
    phase == "Active",
    phase' = "Idle",
    active_gen' = active_gen,
    pending_gen' = pending_gen,
    has_pending' = has_pending,
    applied_gen' = applied_gen,
  }

  action step = any {
    submit_turn,
    start_respawn,
    finish_pending_current,
    arrive_completion,
    complete_turn,
  }

  val no_stale_op_applied = (applied_gen == -1) or (applied_gen == active_gen)
  val monotonic_generation = active_gen >= 0 and pending_gen <= active_gen
  val valid_phase = phase == "Idle" or phase == "Active"
  val inv = no_stale_op_applied and monotonic_generation and valid_phase
}
