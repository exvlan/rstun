/* global process */
/**
 * Trellis OpenCode v2 plugin (single-file shard).
 *
 * OpenCode v2 replaced the v1 factory-function plugin API with
 * `{ id, setup(ctx) }` plus `ctx.session.hook("context")` and
 * `ctx.tool.hook("execute.before")`. This shard keeps the v1 shard
 * (`v1-plugins/`) untouched so each harness generation loads only the
 * plugin shape it understands. `trellis init` / `trellis update` probe
 * `opencode --version` and install the matching shard.
 */

import sessionStart from "../lib/trellis-v2-session-start.js"
import { setup as setupWorkflowState } from "../lib/trellis-v2-workflow-state.js"
import subagentContext from "../lib/trellis-v2-subagent-context.js"
import { setup as setupSpecContext } from "../lib/trellis-v2-spec-context.js"

export default {
  id: "trellis-opencode-v2",
  async setup(pluginCtx) {
    await sessionStart.setup(pluginCtx)
    await setupWorkflowState(pluginCtx)
    await subagentContext.setup(pluginCtx)
    await setupSpecContext(pluginCtx)
  },
}
