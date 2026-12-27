# DClone and Uber/Pandemonium Events

## DClone
Requirements:
- Scope counter/progression to stable GSID.
- Do not scope by public IP or entire realm.
- Every SOJ sale event has a unique ID and source game/worker identity.
- Duplicate delivery and retries must not increment the counter twice.
- State survives worker restart, process replacement and deployment.
- Once verified trigger conditions occur, activate DClone in all eligible active games on that GSID, according to verified 1.14d behavior.
- The engine performs actual spawn, encounter, drops and rewards.

Unknown until researched:
- Exact thresholds or threshold ranges.
- Stage names and progression transitions.
- Whether counter is based on sales, sale announcements or another event.
- Eligible game rules and game creation timing.
- Reset/decay behavior and persistence semantics.
- Exact behavior across worker boundaries.

Do not hard-code community claims. Record evidence, confidence and source date. Put verified values in versioned data/configuration.

## Suggested event envelope
```json
{
  "event_id": "uuid",
  "event_type": "soj_sold",
  "occurred_at": "RFC3339 timestamp",
  "gsid": "stable-logical-server-id",
  "game_id": "engine-independent-game-id",
  "worker_id": "worker-id",
  "payload_version": 1,
  "payload": {}
}
```

The schema is illustrative, not a claim about a wire protocol. Validate and version it.

## Uber/Pandemonium
Target original Expansion mechanics for 1.14d:
- Key acquisition and drop behavior.
- Portal creation and destination behavior.
- Mini-Uber encounters.
- Organ drops and collection.
- Uber Tristram access and encounter.
- Reward drop and eligibility.
- Quest state, party/player and game restrictions.

Research exact behavior. The engine owns all mechanics and rewards. The events service may expose status and metrics, but must not custom-spawn bosses or inject rewards.
