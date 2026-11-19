// Searching the list, and removing a book.
(() => {
  const search = document.createElement("input");
  search.id = "search";
  search.placeholder = "Search";
  search.oninput = () => shelf.render();
  document.getElementById("tools").appendChild(search);
  shelf.filters.push((book) => {
    const text = search.value.trim().toLowerCase();
    return !text || (book.title + " " + book.author).toLowerCase().includes(text);
  });
  shelf.parts.push((book, li) => {
    const remove = document.createElement("button");
    remove.className = "delete";
    remove.textContent = "Remove";
    remove.onclick = () => shelf.act("DELETE", "/api/books/" + book.id);
    li.appendChild(remove);
  });
})();
