"""Small helpers for paginating in-memory collections."""

from dataclasses import dataclass
from typing import Generic, Sequence, TypeVar

T = TypeVar("T")


@dataclass
class Page(Generic[T]):
    items: list[T]
    number: int
    page_size: int
    total_items: int
    total_pages: int

    @property
    def has_next(self) -> bool:
        """Whether another populated page follows this one."""
        return self.number < self.total_pages

    @property
    def has_previous(self) -> bool:
        """Whether an earlier page exists."""
        return self.number > 1 and self.total_pages > 0


def paginate(items: Sequence[T], page: int = 1, page_size: int = 10) -> Page[T]:
    """Return a one-based page, with an empty list for out-of-range pages.

    An empty collection has zero pages. A non-positive page number or page
    size raises ValueError.
    """
    if page < 1:
        raise ValueError("page must be at least 1")
    if page_size < 1:
        raise ValueError("page size must be at least 1")

    total = len(items)
    full_pages, remainder = divmod(total, page_size)
    total_pages = full_pages + bool(remainder)

    if page > total_pages:
        selected = []
    else:
        start = (page - 1) * page_size
        end = min(start + page_size, total - 1)
        selected = list(items[start:end])

    return Page(
        items=selected,
        number=page,
        page_size=page_size,
        total_items=total,
        total_pages=total_pages,
    )
