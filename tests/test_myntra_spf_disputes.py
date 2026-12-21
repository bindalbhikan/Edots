"""Which rejected Myntra SPF claims are disputed, and how."""
import sys
import unittest
from datetime import date
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from edots.workings.myntra_spf import tickets
from edots.workings.myntra_spf import pipeline

TODAY = date(2026, 11, 20)
ROW = {"STATUS": "REJECT", "REASON": "Not_Eligible_delivered_via_OTC", "LAST UPDATED": "02-Nov-2026 15:54", "TICKET ID": "1"}
OPEN_RETURN = {"status": "DELIVERED", "RETURN POD": ""}


class Due(unittest.TestCase):
    def due(self, row=None, master=OPEN_RETURN, final="", worked=True):
        with mock.patch.object(pipeline, "final_status", return_value=final), \
             mock.patch.object(pipeline, "not_worked", return_value=not worked):
            return tickets.dispute_due({**ROW, **(row or {})}, master, TODAY)

    def test_rejected_and_not_received_is_due(self):
        self.assertTrue(self.due())

    def test_received_or_paid_is_left(self):
        self.assertFalse(self.due(final="Return Received"))
        self.assertFalse(self.due(final="SPF Paid"))

    def test_other_status_or_no_master_row_is_left(self):
        self.assertFalse(self.due({"STATUS": "AWAITING_AGENT_RESPONSE"}))
        self.assertFalse(self.due(master=None))

    def test_pod_sjit_and_replaced_tickets_are_left(self):
        self.assertFalse(self.due(master={"RETURN POD": "YES"}))
        self.assertFalse(self.due(worked=False))
        self.assertFalse(self.due({"REASON": "Rejected due to new NON RBNR ticket creation (New ticket: 85)"}))

    def test_rejected_yesterday_is_due_at_once(self):
        # MAIN 10817620 (8 Dec 2026): rejected, disputed by hand, approved; the bot waited 7 days
        self.assertTrue(self.due({"LAST UPDATED": "19-Nov-2026 10:00"}))

    def test_a_set_wait_still_holds(self):
        with mock.patch.dict("os.environ", {"MYNTRA_SPF_DISPUTE_DAYS": "7"}):
            self.assertFalse(self.due({"LAST UPDATED": "18-Nov-2026 10:00"}))
            self.assertFalse(self.due({"LAST UPDATED": ""}))
            self.assertTrue(self.due())


class Text(unittest.TestCase):
    def test_tat_rejection_gets_the_tat_reply(self):
        self.assertIs(tickets.dispute_text({"rejectReason": "Not_Eligible_ticket_raised_within_60_days_TAT"}),
                      tickets.TAT_DISPUTE_TEXT)
        self.assertIs(tickets.dispute_text({"rejectReason": "Not_eligible_tat_less_than_120_days"}), tickets.DISPUTE_TEXT)
        self.assertIs(tickets.dispute_text({}), tickets.DISPUTE_TEXT)


NOT_PICKED = {"STATUS": "REJECT", "REASON": "Not_Eligible_Item_not_picked_by_Myntra", "TICKET ID": "10791077",
              "LAST UPDATED": "06-Dec-2026 14:08", "ORDER LINE ID": "11379212821"}


class NotPicked(unittest.TestCase):
    def test_goes_to_the_tracking_check_not_the_plain_dispute(self):
        with mock.patch.object(pipeline, "final_status", return_value=""), \
             mock.patch.object(pipeline, "not_worked", return_value=False):
            self.assertFalse(tickets.dispute_due(NOT_PICKED, OPEN_RETURN, TODAY))
            self.assertTrue(tickets.pickup_due(NOT_PICKED, None))          # not on the master at all
            self.assertFalse(tickets.pickup_due({**NOT_PICKED, "PICKUP CHECK": "NOT PICKED BY MYNTRA (x)"}, None))
            self.assertFalse(tickets.pickup_due({**NOT_PICKED, "SUPPORT TICKET": "55"}, None))

    def check(self, verdict, live=True):
        portal = mock.Mock()
        portal.spf_claim.return_value = {"status": "REJECT", "trackingId": "MYSP1465289997"}
        row = dict(NOT_PICKED)
        with mock.patch.object(tickets, "track_pickup", return_value=verdict), mock.patch.object(tickets.time, "sleep"):
            lines = tickets.check_pickups(portal, "MAIN", [row], live)
        return portal, row, lines

    def test_picked_up_is_disputed_with_the_tracking(self):
        portal, row, lines = self.check((tickets.PICKED_MARK, "PickupReceived - Hub on 2026-09-10 10:00"))
        comment = portal.spf_dispute.call_args[0][1]
        self.assertIn("MYSP1465289997", comment)
        self.assertIn("PickupReceived", comment)
        self.assertTrue(row["PICKUP CHECK"].startswith(tickets.PICKED_MARK))
        self.assertIn("disputed", lines[0])

    def test_picked_up_but_disputes_off_is_not_marked(self):
        portal, row, _ = self.check((tickets.PICKED_MARK, "x"), live=False)
        portal.spf_dispute.assert_not_called()
        self.assertNotIn("PICKUP CHECK", row)

    def test_not_picked_is_left_and_marked(self):
        portal, row, lines = self.check((tickets.NOT_PICKED_MARK, "no pickup scan, last: RTO"))
        portal.spf_dispute.assert_not_called()
        self.assertTrue(row["PICKUP CHECK"].startswith(tickets.NOT_PICKED_MARK))
        self.assertIn(tickets.NOT_PICKED_STATUS, lines[0])

    def test_no_tracking_changes_nothing(self):
        portal, row, lines = self.check(("", "no tracking data"))
        portal.spf_dispute.assert_not_called()
        self.assertNotIn("PICKUP CHECK", row)
        self.assertIn("not checked", lines[0])

    def test_master_row_reads_received(self):
        from edots.workings.myntra_spf import engine
        rec = {"order_line_id": "11379212821", "MANUAL RETURN STATUS": None}
        typed = {"order_line_id": "11379212822", "MANUAL RETURN STATUS": "Pickup Not Done"}
        with mock.patch.object(engine, "TICKET_DETAILS", []), mock.patch.object(engine, "PARKED", {}):
            engine.ticket_not_picked({"MAIN": [rec, typed]}, [
                {**NOT_PICKED, "PICKUP CHECK": "NOT PICKED BY MYNTRA (MYSP1: x)"},
                {**NOT_PICKED, "ORDER LINE ID": "11379212822", "PICKUP CHECK": "NOT PICKED BY MYNTRA (y)"}])
        self.assertEqual(rec["MANUAL RETURN STATUS"], tickets.NOT_PICKED_STATUS)
        self.assertEqual(typed["MANUAL RETURN STATUS"], "Pickup Not Done")     # what was typed stays
        self.assertIn("RECEIVED", tickets.NOT_PICKED_STATUS.upper())


class MyntraAwbs(unittest.TestCase):
    def test_myntra_forward_awbs_are_ekart(self):
        from edots.workings.awb_tracker import CourierRegistry
        reg = CourierRegistry({})
        for awb in ("MYSP1465289997", "MYSC1338070194", "MYEC1118968134", "MYEP1102835029"):
            self.assertEqual(reg.resolve_name("", awb).name, "EKART", awb)


class Pod(unittest.TestCase):
    def test_pod_sheet_comes_from_agent_work(self):
        folder = mock.Mock()
        folder.download.return_value = Path("x")
        with mock.patch("edots.workings.core.drive.agent_folder", return_value=folder) as af:
            self.assertTrue(pipeline.pod_sheet(Path("in")))
        af.assert_called_once_with("RETURN PODS")
        folder.download.assert_called_once_with("MYNTRA RETURN PICKUP POD.xlsx", Path("in") / "MYNTRA RETURN PICKUP POD.xlsx")
        with mock.patch("edots.workings.core.drive.agent_folder", return_value=None):
            self.assertFalse(pipeline.pod_sheet(Path("in")))


class Delayed(unittest.TestCase):
    ROW = {"CATEGORY": tickets.CATEGORY_NAME[tickets.DELAYED]}

    def due(self, created, flag):
        with mock.patch.object(pipeline, "final_status", return_value=""), \
             mock.patch.object(pipeline, "not_worked", return_value=False), \
             mock.patch.dict("os.environ", {"MYNTRA_SPF_DISPUTE_DELAYED": flag}):
            return tickets.dispute_due({**ROW, **self.ROW}, {"RETURN POD": "", "return_created_date": created}, TODAY)

    def test_any_age_once_switched_on(self):
        self.assertFalse(self.due(date(2026, 5, 1), ""))
        self.assertTrue(self.due(date(2026, 10, 1), "1"))
        self.assertTrue(self.due(date(2026, 5, 1), "1"))


class Open(unittest.TestCase):
    def test_off_only_counts(self):
        portal = mock.Mock()
        lines = tickets.open_disputes(portal, "MAIN", ["1", "2"], live=False)
        self.assertIn("2 due", lines[0])
        portal.spf_dispute.assert_not_called()

    def test_live_works_every_one_and_rechecks_the_status(self):
        portal = mock.Mock()
        portal.spf_claim.side_effect = [{"status": "REJECT"}, {"status": "OPEN"}, {"status": "REJECT"}]
        with mock.patch.object(tickets.time, "sleep"):
            lines = tickets.open_disputes(portal, "MAIN", ["1", "2", "3"], live=True)
        self.assertEqual(portal.spf_dispute.call_count, 2)
        self.assertEqual(portal.spf_claim.call_count, 3)
        self.assertIn("2 opened of 2 due", lines[0])   # 2 = no longer rejected

    def test_one_failure_does_not_stop_the_rest(self):
        portal = mock.Mock()
        portal.spf_claim.return_value = {"status": "REJECT"}
        portal.spf_dispute.side_effect = [RuntimeError("refused"), None]
        with mock.patch.object(tickets.time, "sleep"):
            lines = tickets.open_disputes(portal, "MAIN", ["1", "2"], live=True)
        self.assertIn("1 opened of 2 due, 1 failed", lines[0])


if __name__ == "__main__":
    unittest.main()
