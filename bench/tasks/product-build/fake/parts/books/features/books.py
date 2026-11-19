"""Adding and listing books."""


def show(book):
    return dict(book)


def routes(store, Problem):
    def listing(body):
        return 200, [show(b) for b in store.books.values()]

    def add(body):
        title = str(body.get("title") or "").strip()
        if not title:
            raise Problem(400, "A book needs a title.")
        book = {
            "id": store.next_id,
            "title": title,
            "author": str(body.get("author") or "").strip(),
            "borrower": None,
            "loans": 0,
        }
        store.books[book["id"]] = book
        store.next_id += 1
        return 201, show(book)

    return [("GET", "/api/books", listing), ("POST", "/api/books", add)]
