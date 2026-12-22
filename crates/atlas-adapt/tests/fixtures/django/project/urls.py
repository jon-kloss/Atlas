from django.urls import include, path
from audit import views

urlpatterns = [
    path("api/", include("shop.urls")),
    path("audit/<uuid:key>/", views.detail, name="audit"),
    path("dynamic/", include("dynamic.urls")),
]
