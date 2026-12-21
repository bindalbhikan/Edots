"""eDots - Ecommerce Manager (the system was called Ultron until 20 Dec 2026): an AI e-commerce manager for marketplace sellers. It watches the seller's
report bots, remembers what the owner teaches it, and answers the owner on Telegram. The code is
the same for every seller; each seller's own setup is agent.toml (names, accounts, actions, tools)
plus their secrets.

  core/          config (agent.toml), llm (model + tool loop), memory, approvals, runtime
  agents/        watch (checks bot runs), chat (answers the owner, proposes actions)
  host/          polling: edots-py serve, on the seller's own machine
  tools/         built-in tool sets: runs, omsguru, memory
  portals/       portal clients shared by every seller
  integrations/  GitHub, Telegram, artifact decryption
"""
__version__ = "0.1.0"
NAME = "eDots"
TAGLINE = "Ecommerce Manager"
TITLE = f"{NAME} - {TAGLINE}"
