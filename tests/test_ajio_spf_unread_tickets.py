"""An SPF ticket whose details are not read is named as a source error (the run then posts nothing), never
silently left out: its return would look ticket-free."""
from ultron.workings.ajio_spf import pipeline as sp
from ultron.workings.portals import ajio


class Client:
    def __init__(self, unread=()):
        self.unread = set(unread)

    def ticket_detail(self, tid):
        return None if tid in self.unread else {"ticketId": tid}

    ticket_details = ajio.AjioClient.ticket_details


LISTED = [{"ticketId": n, "ticketType": t} for n, t in (("1", "SPF"), ("2", "spf"), ("3", "GENERAL"))]


def test_every_spf_ticket_read_is_no_error():
    details, error = sp.spf_ticket_details(Client(), LISTED)
    assert [d["ticketId"] for d in details] == ["1", "2"] and error is None


def test_an_unread_spf_ticket_is_named():
    details, error = sp.spf_ticket_details(Client(unread={"2"}), LISTED)
    assert [d["ticketId"] for d in details] == ["1"]
    assert error and "1 of 2" in error and "2" in error


def test_ticket_details_keeps_the_order_and_leaves_out_the_unread():
    c = Client(unread={"b"})
    assert ajio.AjioClient.ticket_details(c, ["a", "b", "c"]) == [{"ticketId": "a"}, {"ticketId": "c"}]
