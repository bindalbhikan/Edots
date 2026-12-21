"""The OMSGuru client lives in edots.portals.omsguru (the same for every seller); the bots
keep importing it from here."""
from edots.portals.omsguru import *  # noqa: F401,F403
from edots.portals.omsguru import BASE_URL, VIEW_ID, OmsGuruClient, OmsGuruError, item_status, parse_order_page, text_of  # noqa: F401
