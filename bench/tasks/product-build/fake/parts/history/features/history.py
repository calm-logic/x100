"""Who has what."""


def routes(store, Problem):
    def loans(body):
        out = [
            {"book": b["id"], "title": b["title"], "name": b["borrower"]}
            for b in store.books.values()
            if b["borrower"]
        ]
        return 200, out

    return [("GET", "/api/loans", loans)]
