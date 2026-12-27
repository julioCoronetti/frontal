module opencode_dekker {
  var interrupt_requested: bool
  var active_pgid: int
  var child_killed: bool
  var spawner_pc: int
  var interrupter_pc: int

  action init = all {
    interrupt_requested' = false,
    active_pgid' = 0,
    child_killed' = false,
    spawner_pc' = 0,
    interrupter_pc' = 0,
  }

  action spawner_publish_pgid = all {
    spawner_pc == 0,
    active_pgid' = 42,
    spawner_pc' = 1,
    interrupt_requested' = interrupt_requested,
    child_killed' = child_killed,
    interrupter_pc' = interrupter_pc,
  }

  action spawner_check_interrupt = all {
    spawner_pc == 1,
    spawner_pc' = 2,
    child_killed' = if (interrupt_requested) true else child_killed,
    interrupt_requested' = interrupt_requested,
    active_pgid' = active_pgid,
    interrupter_pc' = interrupter_pc,
  }

  action interrupter_set_flag = all {
    interrupter_pc == 0,
    interrupt_requested' = true,
    interrupter_pc' = 1,
    active_pgid' = active_pgid,
    child_killed' = child_killed,
    spawner_pc' = spawner_pc,
  }

  action interrupter_check_pgid = all {
    interrupter_pc == 1,
    interrupter_pc' = 2,
    child_killed' = if (active_pgid > 0) true else child_killed,
    interrupt_requested' = interrupt_requested,
    active_pgid' = active_pgid,
    spawner_pc' = spawner_pc,
  }

  action idle = all {
    spawner_pc == 2,
    interrupter_pc == 2,
    interrupt_requested' = interrupt_requested,
    active_pgid' = active_pgid,
    child_killed' = child_killed,
    spawner_pc' = spawner_pc,
    interrupter_pc' = interrupter_pc,
  }

  action step = any {
    spawner_publish_pgid,
    spawner_check_interrupt,
    interrupter_set_flag,
    interrupter_check_pgid,
    idle,
  }

  val no_lost_interrupt =
    (spawner_pc == 2 and interrupter_pc == 2) implies child_killed
  val inv = no_lost_interrupt
}
