from django.urls import path
from . import views
from .views import Receipt as Invoice

urlpatterns = [
    path("orders/<int:pk>/", views.detail, name="order"),
    path(
        "receipts/<int:pk>/",
        Invoice.as_view(),
        name="receipt",
    ),
]
