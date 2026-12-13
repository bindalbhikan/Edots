"""An AJIO SPF ticket is followed up by ajio-spf, whatever case the portal writes its type in: this run's
follow-up comments never go on it too."""
from datetime import date

from ultron.workings.ticket_followup import pipeline as tf


class Client:
    def __init__(self, kind):
        self.kind = kind

    def ticket_list(self, start, end):
        return [{"ticketId": "T1", "ticketType": self.kind, "subCategory": "Short Pickup", "status": "OPEN",
                 "createdDate": "2026-12-01"}]


def test_an_spf_ticket_in_any_case_is_left_to_ajio_spf():
    for kind in ("SPF", "Spf", "spf", " spf "):
        row = tf.ajio_rows(Client(kind), date(2026, 12, 12))[0]
        assert row["FOLLOWED UP BY"] == tf.BY_SPF, kind
        assert row["TYPE"] == "SPF"
