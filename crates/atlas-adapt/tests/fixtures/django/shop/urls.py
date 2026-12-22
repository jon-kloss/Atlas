from django.urls import include, path as route

urlpatterns = (
    route("stores/<slug:store>/", include("shop.orders.urls")),
)
