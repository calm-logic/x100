// The page's core: the list of books and adding one. Other scripts add to each book's line
// (`parts`), choose which books show (`filters`) and draw beside the list (`after`).
const shelf = {
  books: [],
  parts: [],
  filters: [],
  after: [],

  async api(method, path, body) {
    const options = { method, headers: { "Content-Type": "application/json" } };
    if (body !== undefined) options.body = JSON.stringify(body);
    const response = await fetch(path, options);
    const text = await response.text();
    const data = text ? JSON.parse(text) : null;
    return { ok: response.ok, data };
  },

  // What the builder did, and what came of it: the API's problem, or nothing.
  async act(method, path, body) {
    const answer = await this.api(method, path, body);
    document.getElementById("error").textContent =
      answer.ok ? "" : (answer.data && answer.data.error) || "Something went wrong.";
    await this.refresh();
    return answer;
  },

  // Draws the list again only when the answer is the latest asked for and differs from what is
  // drawn, so a slow answer never undoes a newer one and a field being typed in stays.
  async refresh() {
    const asked = (this.asked = (this.asked || 0) + 1);
    const answer = await this.api("GET", "/api/books");
    if (!answer.ok || asked !== this.asked) return;
    const seen = JSON.stringify(answer.data);
    if (seen === this.seen) return;
    this.seen = seen;
    this.books = answer.data;
    this.render();
  },

  render() {
    const n = this.books.length;
    document.getElementById("count").textContent = n + (n === 1 ? " book" : " books");
    const list = document.getElementById("books");
    list.innerHTML = "";
    for (const book of this.books) {
      if (!this.filters.every((keep) => keep(book))) continue;
      const li = document.createElement("li");
      li.className = "book";
      const field = (name, text) => {
        const span = document.createElement("span");
        span.className = name;
        span.textContent = text;
        li.appendChild(span);
        li.appendChild(document.createTextNode(" "));
      };
      field("title", book.title);
      field("author", book.author);
      field("status", book.borrower ? "On loan to " + book.borrower : "Available");
      for (const part of this.parts) part(book, li);
      list.appendChild(li);
    }
    for (const draw of this.after) draw();
  },
};

document.getElementById("add-book").addEventListener("submit", async (event) => {
  event.preventDefault();
  const title = document.getElementById("title");
  const author = document.getElementById("author");
  const answer = await shelf.api("POST", "/api/books", { title: title.value, author: author.value });
  if (answer.ok) {
    title.value = "";
    author.value = "";
  }
  document.getElementById("error").textContent =
    answer.ok ? "" : (answer.data && answer.data.error) || "Something went wrong.";
  await shelf.refresh();
});
