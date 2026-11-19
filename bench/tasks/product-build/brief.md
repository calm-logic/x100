Shelf: a book-lending app for a small office

Build Shelf, a web app with a JSON API, in this repository. The people of a small office use it to keep
track of their shared bookshelf: which books there are, who has borrowed which, and what is free.

How it runs. `PORT=<n> python3 app.py`, from the repository's root, starts it listening on 127.0.0.1 at
that port. Use Python 3's standard library only: no package can be installed. Data is kept in memory, so a
restart may lose it.

The page, at `/`:

- An `h1` heading, "Shelf".
- A form `#add-book` with the fields `#title` and `#author` and the button `#add`. Adding a book puts it
  on the list. A book needs a title: without one the page shows a message in `#error` and adds nothing.
  The author may be left empty.
- `#count` says how many books there are: "0 books", "1 book", "3 books".
- The list `#books`, holding one `li.book` per book shown and nothing else, oldest first. Each shows
  `.title`, `.author` and `.status`, which reads "Available" or "On loan to <name>".
- On each book, a field `.borrower` and a button `.borrow`, which lends the book to the name typed. A name
  is needed, and a book on loan cannot be lent again. A book on loan has a `.return` button, which makes it
  available.
- A field `#search`: while it holds text, the list shows only the books whose title or author contains
  it, ignoring case.
- A `.delete` button on each book, which removes it. A book on loan cannot be removed.
- Each book's `.loans` says how many times it has been lent: "Lent 0 times", "Lent 1 time", "Lent 2
  times".
- The list `#on-loan` says who has what: one `li` per book on loan and nothing else, reading "<name>:
  <title>".
- Problems show in `#error`. No button is ever disabled: a click on one that cannot do its work shows
  why in `#error`. Every change shows on the page without a reload.

The API takes and gives JSON:

- `GET /api/books` gives every book, oldest first, as `{"id", "title", "author", "borrower", "loans"}`,
  with `borrower` null for a book that is available. A book's `id` is a whole number: the first book
  added is 1, the next 2, and so on.
- `POST /api/books` with `{"title", "author"}` adds a book and answers 201 with it, or 400 with
  `{"error": "<why>"}` when there is no title. `author` may be left out.
- `POST /api/books/<id>/borrow` with `{"name"}` answers 200 with the book; 400 without a name, 409 with
  `{"error": "<why>"}` when the book is on loan, 404 when there is no such book.
- `POST /api/books/<id>/return` answers 200 with the book; 409 when the book is not on loan, 404 when
  there is no such book.
- `DELETE /api/books/<id>` answers 204; 409 when the book is on loan, 404 when there is no such book.
- `GET /api/loans` gives the books on loan as `{"book", "title", "name"}`, `book` being the book's id.

How it is scored. A hidden acceptance suite of user flows, each run in a browser against the app built
from the main branch. After each round you get how many flows passed and the names of those that failed.
