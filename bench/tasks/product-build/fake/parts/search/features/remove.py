"""Removing a book."""


def routes(store, Problem):
    def remove(body, book_id):
        book = store.book(book_id)
        if book["borrower"]:
            raise Problem(409, "A book on loan cannot be removed.")
        del store.books[book["id"]]
        return 204, None

    return [("DELETE", r"/api/books/(\d+)", remove)]
