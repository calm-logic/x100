"""Lending a book and taking it back."""


def routes(store, Problem):
    def borrow(body, book_id):
        book = store.book(book_id)
        name = str(body.get("name") or "").strip()
        if not name:
            raise Problem(400, "Say who is borrowing the book.")
        if book["borrower"]:
            raise Problem(409, "That book is on loan to " + book["borrower"] + ".")
        book["borrower"] = name
        book["loans"] += 1
        return 200, dict(book)

    def give_back(body, book_id):
        book = store.book(book_id)
        if not book["borrower"]:
            raise Problem(409, "That book is not on loan.")
        book["borrower"] = None
        return 200, dict(book)

    return [
        ("POST", r"/api/books/(\d+)/borrow", borrow),
        ("POST", r"/api/books/(\d+)/return", give_back),
    ]
