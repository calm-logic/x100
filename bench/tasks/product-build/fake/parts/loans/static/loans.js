// Lending a book to someone, and taking it back.
shelf.parts.push((book, li) => {
  if (book.borrower) {
    const back = document.createElement("button");
    back.className = "return";
    back.textContent = "Return";
    back.onclick = () => shelf.act("POST", "/api/books/" + book.id + "/return");
    li.appendChild(back);
    return;
  }
  const who = document.createElement("input");
  who.className = "borrower";
  who.placeholder = "Who?";
  const lend = document.createElement("button");
  lend.className = "borrow";
  lend.textContent = "Lend";
  lend.onclick = () => shelf.act("POST", "/api/books/" + book.id + "/borrow", { name: who.value });
  li.appendChild(who);
  li.appendChild(lend);
});
